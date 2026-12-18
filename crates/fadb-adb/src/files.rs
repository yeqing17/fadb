use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

use tokio_util::sync::CancellationToken;

use fadb_domain::{
    BridgeError, ErrorCode, OverwritePolicy, RemoteFileEntry, RemoteFileKind, RemotePath,
};

use crate::{FileTransferProgress, TransferProgressCallback, process};

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5 * 60);
// Listing spends one device process per entry (`stat`), so a media folder with
// thousands of entries outruns the global command budget. Give the listing its
// own ceiling; the backend runs it off the UI thread either way.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const METADATA_LIMIT: usize = 8 * 1024 * 1024;
const STDERR_LIMIT: usize = 1024 * 1024;
// Probing bytes costs one short shell roundtrip. Keep it much cheaper than the
// transfer itself while still giving the UI several updates per second.
const PROGRESS_POLL_INTERVAL: Duration = Duration::from_millis(180);
const REMOTE_SIZE_TIMEOUT: Duration = Duration::from_secs(2);
const REMOTE_SIZE_SCRIPT: &str = r#"file=$1
[ -f "$file" ] || exit 4
size=$(stat -L -c %s "$file" 2>/dev/null || busybox stat -L -c %s "$file" 2>/dev/null || toybox stat -L -c %s "$file" 2>/dev/null || /system/bin/busybox stat -L -c %s "$file" 2>/dev/null || /system/bin/toybox stat -L -c %s "$file" 2>/dev/null || wc -c < "$file" 2>/dev/null || busybox wc -c < "$file" 2>/dev/null || toybox wc -c < "$file" 2>/dev/null || /system/bin/busybox wc -c < "$file" 2>/dev/null || /system/bin/toybox wc -c < "$file" 2>/dev/null) || exit 5
[ -n "$size" ] || exit 5
echo "$size""#;
// One adb roundtrip for the whole listing: the leading `t` record carries the
// device clock (previously a second, serialized `adb shell date +%s` probe),
// and each entry spends a single `stat` process on all three metadata fields
// instead of three (forks dominate large directories on slow devices). `|`
// is safe as the in-record separator: size/mtime/perms are digits and rwx
// letters only — file names never pass through stat.
//
// The first two lines are the difference between "empty folder" and "could not
// list": without them a missing or unreadable directory leaves every glob
// unexpanded, every `[ -e ]` test fails, and the loop still exits 0 having
// printed nothing but the clock record. 23 and 24 are mapped to real errors in
// `check_listing_output`; they run before the clock record, so a failed
// listing never looks like a successful empty one.
//
// Minimal Android builds (for example older set-top boxes) ship BusyBox but
// no standalone `printf`/`stat` on PATH. Probe once for a usable emitter so a
// missing `printf` builtin does not turn every listing into an error, and
// tolerate a missing stat implementation: names and kinds are still useful
// when metadata is unavailable. Exit 25 means no NUL-capable emitter exists.
const LIST_SCRIPT: &str = r#"directory=$1
[ -d "$directory" ] || exit 23
[ -r "$directory" ] && [ -x "$directory" ] || exit 24
if printf '' >/dev/null 2>&1; then
  emit() { printf "$@"; }
elif busybox printf '' >/dev/null 2>&1; then
  emit() { busybox printf "$@"; }
elif toybox printf '' >/dev/null 2>&1; then
  emit() { toybox printf "$@"; }
elif /system/bin/busybox printf '' >/dev/null 2>&1; then
  emit() { /system/bin/busybox printf "$@"; }
elif /system/bin/toybox printf '' >/dev/null 2>&1; then
  emit() { /system/bin/toybox printf "$@"; }
else
  exit 25
fi
now=$(date +%s 2>/dev/null || busybox date +%s 2>/dev/null || toybox date +%s 2>/dev/null || true)
emit 't\034%s\000' "$now"
if stat -c '%s|%Y|%A' / >/dev/null 2>&1; then
  read_metadata() { stat -c '%s|%Y|%A' "$1" 2>/dev/null; }
elif busybox stat -c '%s|%Y|%A' / >/dev/null 2>&1; then
  read_metadata() { busybox stat -c '%s|%Y|%A' "$1" 2>/dev/null; }
elif toybox stat -c '%s|%Y|%A' / >/dev/null 2>&1; then
  read_metadata() { toybox stat -c '%s|%Y|%A' "$1" 2>/dev/null; }
elif /system/bin/busybox stat -c '%s|%Y|%A' / >/dev/null 2>&1; then
  read_metadata() { /system/bin/busybox stat -c '%s|%Y|%A' "$1" 2>/dev/null; }
elif /system/bin/toybox stat -c '%s|%Y|%A' / >/dev/null 2>&1; then
  read_metadata() { /system/bin/toybox stat -c '%s|%Y|%A' "$1" 2>/dev/null; }
else
  read_metadata() { :; }
fi
for entry in "$directory"/* "$directory"/.[!.]* "$directory"/..?*; do
  [ -e "$entry" ] || [ -L "$entry" ] || continue
  name=${entry##*/}
  if [ -L "$entry" ]; then kind=l
    if [ -d "$entry" ]; then target=d
    elif [ -f "$entry" ]; then target=f
    else target=o; fi
  elif [ -d "$entry" ]; then kind=d; target=d
  elif [ -f "$entry" ]; then kind=f; target=f
  else kind=o; target=o; fi
  metadata=$(read_metadata "$entry")
  emit '%s\034%s\034%s\034%s\000' "$kind" "$name" "$target" "$metadata"
done"#;

/// Quote `word` for POSIX shells so it survives the remote shell verbatim.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// Build `adb shell` arguments carrying `script` and its positional arguments
/// as a single pre-quoted command line. Devices without the shell v2 protocol
/// receive `adb shell` arguments joined by spaces and re-parsed by the remote
/// shell, so passing the script as separate arguments breaks multi-word
/// scripts; one pre-quoted string parses identically either way.
fn shell_arguments(
    serial: &fadb_domain::DeviceSerial,
    script: &str,
    positional: &[&str],
) -> Vec<OsString> {
    let mut command = format!("sh -c {}", shell_quote(script));
    for argument in positional {
        command.push(' ');
        command.push_str(&shell_quote(argument));
    }
    vec![
        OsString::from("-s"),
        OsString::from(serial.as_str()),
        OsString::from("shell"),
        OsString::from(command),
    ]
}

pub(crate) async fn list_directory(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    path: &RemotePath,
    timeout: Duration,
) -> Result<Vec<RemoteFileEntry>, BridgeError> {
    let output = process::run_bounded(
        executable,
        shell_arguments(serial, LIST_SCRIPT, &["fadb-files", path.as_str()]),
        timeout.max(LIST_TIMEOUT),
        METADATA_LIMIT,
        STDERR_LIMIT,
    )
    .await?;
    check_listing_output(path, &output)?;
    let host_now_seconds = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default(),
    )
    .unwrap_or_default();
    let entries = parse_directory_entries(path, &output.stdout, host_now_seconds)?;
    tracing::debug!(
        path = %path,
        entries = entries.len(),
        exit = ?output.exit_code,
        "directory listed"
    );
    Ok(entries)
}

/// Rejects a listing the device never actually produced, so the panel can
/// distinguish "this directory is empty" from "this directory could not be
/// read". `LIST_SCRIPT` exits 23 for a missing/non-directory path and 24 for a
/// directory the shell cannot see into. Every successful listing starts with
/// the clock record, so an empty stdout means the device swallowed the failure
/// (an old platform-tools that does not report exit codes, for instance) and
/// must not become an empty `Ok`.
fn check_listing_output(
    path: &RemotePath,
    output: &process::ProcessOutput,
) -> Result<(), BridgeError> {
    let exit = output.exit_code;
    match exit {
        Some(23) => {
            tracing::warn!(path = %path, exit = ?exit, "directory is missing");
            return Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.list_not_directory",
                path.to_string(),
            ));
        }
        Some(24) => {
            tracing::warn!(path = %path, exit = ?exit, "directory is unreadable");
            return Err(BridgeError::new(
                ErrorCode::PermissionDenied,
                "file.list_unreadable",
                path.to_string(),
            ));
        }
        Some(25) => {
            tracing::warn!(
                path = %path,
                exit = ?exit,
                "no usable printf implementation for directory listing"
            );
            return Err(BridgeError::new(
                ErrorCode::AdbFailed,
                "file.list_unsupported_shell",
                path.to_string(),
            ));
        }
        _ => {}
    }
    if output.stdout.is_empty() {
        tracing::warn!(
            path = %path,
            exit = ?exit,
            stdout_bytes = 0,
            stderr = %String::from_utf8_lossy(&output.stderr).trim(),
            "directory listing returned no data"
        );
        return Err(BridgeError::new(
            ErrorCode::AdbFailed,
            "file.list_no_output",
            path.to_string(),
        ));
    }
    if exit != Some(0) {
        let error = map_command_error(&output.stderr, "file.list_failed");
        tracing::warn!(
            path = %path,
            exit = ?exit,
            stdout_bytes = output.stdout.len(),
            stderr = %String::from_utf8_lossy(&output.stderr).trim(),
            "directory listing failed"
        );
        return Err(error);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn push_file(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    local_path: &Path,
    remote_path: &RemotePath,
    overwrite: OverwritePolicy,
    cancellation: CancellationToken,
    progress: Option<TransferProgressCallback>,
    timeout: Duration,
) -> Result<(), BridgeError> {
    let metadata = tokio::fs::metadata(local_path).await.map_err(|error| {
        BridgeError::new(
            ErrorCode::PathNotFound,
            "file.local_source_missing",
            error.to_string(),
        )
    })?;
    if !metadata.is_file() {
        return Err(BridgeError::invalid_input("file.local_source_not_file"));
    }
    if overwrite == OverwritePolicy::Deny && remote_exists(executable, serial, remote_path).await? {
        return Err(BridgeError::new(
            ErrorCode::AlreadyExists,
            "file.remote_exists",
            remote_path.to_string(),
        ));
    }
    let total = metadata.len();
    // Replacing an existing file may leave its old bytes visible until adb
    // truncates it. Seed the monitor with that size so those stale bytes are
    // never announced as newly uploaded data. If the probe is unsupported we
    // cannot distinguish old from new bytes and silently skip progress.
    let baseline = if overwrite == OverwritePolicy::ReplaceConfirmed
        && remote_exists(executable, serial, remote_path).await?
    {
        let Some(size) =
            remote_file_size(executable, serial, remote_path, cancellation.clone()).await
        else {
            // The destination exists but its size cannot be sampled. Do not
            // mistake stale bytes for uploaded data; the transfer itself still
            // works, just without progress.
            return run_transfer(
                executable,
                vec![
                    OsString::from("-s"),
                    OsString::from(serial.as_str()),
                    OsString::from("push"),
                    local_path.as_os_str().to_owned(),
                    OsString::from(remote_path.as_str()),
                ],
                "file.upload_failed",
                cancellation,
                timeout,
            )
            .await;
        };
        Some(size)
    } else {
        None
    };
    let stop = CancellationToken::new();
    if let Some(callback) = progress.as_ref() {
        callback(FileTransferProgress {
            transferred: 0,
            total: Some(total),
        });
    }
    let monitor = progress.clone().map(|callback| {
        tokio::spawn(monitor_upload(
            executable.to_path_buf(),
            serial.clone(),
            remote_path.clone(),
            total,
            baseline,
            callback,
            stop.clone(),
        ))
    });
    let result = run_transfer(
        executable,
        vec![
            OsString::from("-s"),
            OsString::from(serial.as_str()),
            OsString::from("push"),
            local_path.as_os_str().to_owned(),
            OsString::from(remote_path.as_str()),
        ],
        "file.upload_failed",
        cancellation,
        timeout,
    )
    .await;
    stop.cancel();
    if let Some(handle) = monitor {
        let _ = handle.await;
    }
    if result.is_ok()
        && let Some(callback) = progress.as_ref()
    {
        // The last monitor tick can precede adb's final write and exit. Always
        // publish the verified total on success so the UI never sticks below
        // 100% while waiting for the completion event.
        callback(FileTransferProgress {
            transferred: total,
            total: Some(total),
        });
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn pull_file(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    remote_path: &RemotePath,
    local_path: &Path,
    overwrite: OverwritePolicy,
    cancellation: CancellationToken,
    progress: Option<TransferProgressCallback>,
    timeout: Duration,
) -> Result<(), BridgeError> {
    let existing_metadata = tokio::fs::symlink_metadata(local_path).await.ok();
    if let Some(metadata) = existing_metadata.as_ref() {
        if metadata.file_type().is_symlink() {
            return Err(BridgeError::new(
                ErrorCode::PermissionDenied,
                "file.local_symlink_refused",
                local_path.display().to_string(),
            ));
        }
        if overwrite == OverwritePolicy::Deny {
            return Err(BridgeError::new(
                ErrorCode::AlreadyExists,
                "file.local_exists",
                local_path.display().to_string(),
            ));
        }
    }
    let baseline = existing_metadata
        .as_ref()
        .filter(|metadata| metadata.is_file())
        .map(std::fs::Metadata::len);
    let total = remote_file_size(executable, serial, remote_path, cancellation.clone()).await;
    let stop = CancellationToken::new();
    if let Some(callback) = progress.as_ref() {
        callback(FileTransferProgress {
            transferred: 0,
            total,
        });
    }
    let monitor = progress.clone().map(|callback| {
        tokio::spawn(monitor_download(
            local_path.to_path_buf(),
            total,
            baseline,
            callback,
            stop.clone(),
        ))
    });
    let result = run_transfer(
        executable,
        vec![
            OsString::from("-s"),
            OsString::from(serial.as_str()),
            OsString::from("pull"),
            OsString::from(remote_path.as_str()),
            local_path.as_os_str().to_owned(),
        ],
        "file.download_failed",
        cancellation,
        timeout,
    )
    .await;
    stop.cancel();
    if let Some(handle) = monitor {
        let _ = handle.await;
    }
    if result.is_ok()
        && let Some(callback) = progress.as_ref()
    {
        let transferred = total.unwrap_or_else(|| {
            std::fs::metadata(local_path)
                .ok()
                .filter(std::fs::Metadata::is_file)
                .map_or(0, |metadata| metadata.len())
        });
        callback(FileTransferProgress { transferred, total });
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn monitor_upload(
    executable: PathBuf,
    serial: fadb_domain::DeviceSerial,
    remote_path: RemotePath,
    total: u64,
    baseline: Option<u64>,
    progress: TransferProgressCallback,
    stop: CancellationToken,
) {
    let mut previous = baseline.unwrap_or(0);
    let mut reset_seen = baseline.is_none_or(|size| size == 0);
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep(PROGRESS_POLL_INTERVAL) => {}
        }
        let Some(size) = remote_file_size(&executable, &serial, &remote_path, stop.clone()).await
        else {
            continue;
        };
        if let Some(bytes) = observed_bytes(size, &mut previous, &mut reset_seen) {
            progress(FileTransferProgress {
                transferred: bytes.min(total),
                total: Some(total),
            });
        }
    }
}

async fn monitor_download(
    local_path: PathBuf,
    total: Option<u64>,
    baseline: Option<u64>,
    progress: TransferProgressCallback,
    stop: CancellationToken,
) {
    let mut previous = baseline.unwrap_or(0);
    let mut reset_seen = baseline.is_none_or(|size| size == 0);
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep(PROGRESS_POLL_INTERVAL) => {}
        }
        let Ok(metadata) = tokio::fs::metadata(&local_path).await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if let Some(bytes) = observed_bytes(metadata.len(), &mut previous, &mut reset_seen) {
            progress(FileTransferProgress {
                transferred: total.map_or(bytes, |total| bytes.min(total)),
                total,
            });
        }
    }
}

/// Returns `false` while an overwritten destination still shows its old size,
/// then `true` once the destination has changed and transfers are worth
/// reporting. This avoids reporting stale bytes as progress before truncation.
fn observed_bytes(size: u64, previous: &mut u64, reset_seen: &mut bool) -> Option<u64> {
    if !*reset_seen {
        if size == *previous {
            return None;
        }
        *reset_seen = true;
    }
    *previous = size;
    Some(size)
}

async fn remote_file_size(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    path: &RemotePath,
    cancellation: CancellationToken,
) -> Option<u64> {
    let output = process::run_bounded_cancellable(
        executable,
        shell_arguments(serial, REMOTE_SIZE_SCRIPT, &["fadb-files", path.as_str()]),
        REMOTE_SIZE_TIMEOUT,
        256,
        1024,
        cancellation,
    )
    .await
    .ok()?;
    if output.exit_code != Some(0) {
        return None;
    }
    parse_size_output(&output.stdout)
}

fn parse_size_output(stdout: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(stdout).ok()?;
    text.split_whitespace()
        .rev()
        .find_map(|token| token.parse::<u64>().ok())
}

pub(crate) async fn create_directory(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    path: &RemotePath,
    timeout: Duration,
) -> Result<(), BridgeError> {
    run_remote_mutation(
        executable,
        serial,
        "[ ! -e \"$1\" ] && [ ! -L \"$1\" ] || exit 17; mkdir -- \"$1\"",
        &[path],
        timeout,
        "file.create_directory_failed",
    )
    .await
}

pub(crate) async fn rename_entry(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    source: &RemotePath,
    destination: &RemotePath,
    timeout: Duration,
) -> Result<(), BridgeError> {
    if source.as_str() == "/" || source == destination {
        return Err(BridgeError::invalid_input("file.rename_invalid"));
    }
    run_remote_mutation(
        executable,
        serial,
        "([ -e \"$1\" ] || [ -L \"$1\" ]) || exit 2; ([ ! -e \"$2\" ] && [ ! -L \"$2\" ]) || exit 17; mv -- \"$1\" \"$2\"",
        &[source, destination],
        timeout,
        "file.rename_failed",
    )
    .await
}

pub(crate) async fn delete_file(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    path: &RemotePath,
    timeout: Duration,
) -> Result<(), BridgeError> {
    if path.as_str() == "/" {
        return Err(BridgeError::invalid_input("file.delete_invalid"));
    }
    run_remote_mutation(
        executable,
        serial,
        "[ -e \"$1\" ] || [ -L \"$1\" ] || exit 22; rm -r -- \"$1\"",
        &[path],
        timeout,
        "file.delete_failed",
    )
    .await
}

async fn run_remote_mutation(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    script: &str,
    paths: &[&RemotePath],
    timeout: Duration,
    message_key: &'static str,
) -> Result<(), BridgeError> {
    let mut positional = vec!["fadb-files"];
    positional.extend(paths.iter().map(|path| path.as_str()));
    let output = process::run_bounded(
        executable,
        shell_arguments(serial, script, &positional),
        timeout,
        4096,
        STDERR_LIMIT,
    )
    .await?;
    if output.exit_code == Some(0) {
        return Ok(());
    }
    let error = match output.exit_code {
        Some(17) => BridgeError::new(
            ErrorCode::AlreadyExists,
            "file.remote_exists",
            "destination already exists",
        ),
        Some(22) => BridgeError::invalid_input("file.delete_not_regular_file"),
        _ => map_command_error(&output.stderr, message_key),
    };
    Err(error)
}

async fn remote_exists(
    executable: &Path,
    serial: &fadb_domain::DeviceSerial,
    path: &RemotePath,
) -> Result<bool, BridgeError> {
    let output = process::run_bounded(
        executable,
        shell_arguments(
            serial,
            // Some adb/device combinations (including the E900 set-top box)
            // always return exit status 0 for `adb shell`, so the answer must
            // be carried in stdout instead of the process exit code.
            "if [ -e \"$1\" ] || [ -L \"$1\" ]; then echo yes; else echo no; fi",
            &["fadb-files", path.as_str()],
        ),
        Duration::from_secs(8),
        1024,
        1024,
    )
    .await?;
    parse_exists_output(&output.stdout).ok_or_else(|| {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        BridgeError::new(
            ErrorCode::AdbFailed,
            "file.exists_probe_failed",
            if detail.is_empty() {
                "device returned an invalid exists probe response".to_owned()
            } else {
                detail
            },
        )
    })
}

fn parse_exists_output(stdout: &[u8]) -> Option<bool> {
    match stdout.trim_ascii() {
        b"yes" => Some(true),
        b"no" => Some(false),
        _ => None,
    }
}

async fn run_transfer(
    executable: &Path,
    arguments: Vec<OsString>,
    message_key: &'static str,
    cancellation: CancellationToken,
    timeout: Duration,
) -> Result<(), BridgeError> {
    let output = process::run_bounded_cancellable(
        executable,
        arguments,
        TRANSFER_TIMEOUT.max(timeout),
        64 * 1024,
        STDERR_LIMIT,
        cancellation,
    )
    .await?;
    if output.exit_code == Some(0) {
        Ok(())
    } else {
        Err(map_command_error(&output.stderr, message_key))
    }
}

fn parse_directory_entries(
    directory: &RemotePath,
    output: &[u8],
    host_now_seconds: i64,
) -> Result<Vec<RemoteFileEntry>, BridgeError> {
    let text = |bytes: &[u8]| {
        String::from_utf8(bytes.to_vec()).map_err(|error| {
            BridgeError::new(
                ErrorCode::AdbFailed,
                "file.name_not_utf8",
                error.to_string(),
            )
        })
    };
    let mut utc_offset_seconds: i64 = 0;
    let mut entries = Vec::new();
    for record in output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let fields = record.split(|byte| *byte == 0x1c).collect::<Vec<_>>();
        match fields.as_slice() {
            // Leading clock record: `t\034<device unix seconds>` used to
            // render timestamps in the device's own timezone.
            [b"t", now] => {
                if let Ok(device_now) = text(now)?.trim().parse::<i64>() {
                    // Round to 15 minutes so small clock skew does not leak
                    // into timestamps.
                    utc_offset_seconds = ((device_now - host_now_seconds + 450) / 900) * 900;
                }
            }
            [kind, name, target, metadata] => {
                let parsed_kind = match *kind {
                    b"d" => RemoteFileKind::Directory,
                    b"f" => RemoteFileKind::File,
                    b"l" => RemoteFileKind::Symlink,
                    _ => RemoteFileKind::Other,
                };
                let target_kind = match *target {
                    b"d" => Some(RemoteFileKind::Directory),
                    b"f" => Some(RemoteFileKind::File),
                    b"o" => Some(RemoteFileKind::Other),
                    _ => None,
                };
                // `<size>|<mtime>|<permissions>`; wholly empty when stat is
                // unavailable on the device.
                let metadata = text(metadata)?;
                let mut parts = metadata.split('|');
                let name = text(name)?;
                entries.push(RemoteFileEntry {
                    path: directory.join_component(&name)?,
                    name,
                    kind: parsed_kind,
                    // Only symlinks carry a resolved target; regular entries
                    // are what they are.
                    target_kind: if parsed_kind == RemoteFileKind::Symlink {
                        target_kind
                    } else {
                        None
                    },
                    size_bytes: parts.next().unwrap_or_default().parse().ok(),
                    modified_unix_seconds: parts.next().unwrap_or_default().parse().ok(),
                    permissions: parts
                        .next()
                        .filter(|permissions| !permissions.is_empty())
                        .map(str::to_owned),
                });
            }
            _ => {
                return Err(BridgeError::new(
                    ErrorCode::AdbFailed,
                    "file.list_invalid_record",
                    "device returned an invalid directory record",
                ));
            }
        }
    }
    for entry in &mut entries {
        if let Some(seconds) = entry.modified_unix_seconds {
            entry.modified_unix_seconds = Some(seconds + utc_offset_seconds);
        }
    }
    entries.sort_by(|left, right| {
        let left_rank = u8::from(left.kind != RemoteFileKind::Directory);
        let right_rank = u8::from(right.kind != RemoteFileKind::Directory);
        left_rank
            .cmp(&right_rank)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(entries)
}

fn map_command_error(stderr: &[u8], message_key: &'static str) -> BridgeError {
    let detail = String::from_utf8_lossy(stderr).trim().to_owned();
    let lower = detail.to_ascii_lowercase();
    let code = if lower.contains("permission denied") {
        ErrorCode::PermissionDenied
    } else if lower.contains("no such file") || lower.contains("not found") {
        ErrorCode::PathNotFound
    } else {
        ErrorCode::AdbFailed
    };
    BridgeError::new(
        code,
        message_key,
        if detail.is_empty() {
            "adb file command failed".to_owned()
        } else {
            detail
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_delimited_directory_entries() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        // Device clock runs exactly one hour ahead of the host clock.
        let output = b"t\x1c1700003600\0\
d\x1cDownload\x1cd\x1c4096|1700000000|drwxr-xr-x\0\
f\x1cspace name.txt\x1cf\x1c12|1690000000|-rw-r--r--\0";
        let entries =
            parse_directory_entries(&directory, output, 1_700_000_000).expect("valid listing");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "Download");
        assert_eq!(entries[0].target_kind, None);
        // Timestamps are shifted into the device's timezone.
        assert_eq!(
            entries[0].modified_unix_seconds,
            Some(1_700_000_000 + 3_600)
        );
        assert_eq!(entries[1].path.as_str(), "/sdcard/space name.txt");
        assert_eq!(entries[1].permissions.as_deref(), Some("-rw-r--r--"));
    }

    #[test]
    fn resolves_symlink_target_kinds() {
        let directory = RemotePath::new("/").expect("valid path");
        let output = b"t\x1c\0\
l\x1csdcard\x1cd\x1c|1690000000|lrw-r--r--\0\
l\x1cbroken\x1co\x1c||\0\
l\x1clink.txt\x1cf\x1c12|1690000000|lrwxrwxrwx\0";
        let entries = parse_directory_entries(&directory, output, 0).expect("valid listing");
        // Entries are sorted by name within the same kind.
        assert_eq!(entries[0].name, "broken");
        assert_eq!(entries[0].kind, RemoteFileKind::Symlink);
        assert_eq!(entries[0].target_kind, Some(RemoteFileKind::Other));
        assert_eq!(entries[1].target_kind, Some(RemoteFileKind::File));
        assert_eq!(entries[2].name, "sdcard");
        assert_eq!(entries[2].target_kind, Some(RemoteFileKind::Directory));
    }

    #[test]
    fn clock_offset_rounds_to_quarter_hours() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        let listing = |device_now: i64| {
            let output = format!("t\x1c{device_now}\0f\x1ca.txt\x1cf\x1c1|1000000|-rw-r--r--\0");
            parse_directory_entries(&directory, output.as_bytes(), 1_000_000)
                .expect("valid listing")
        };
        // 449s of skew rounds down to 0, the 450s midpoint rounds up to 900.
        assert_eq!(listing(1_000_449)[0].modified_unix_seconds, Some(1_000_000));
        assert_eq!(listing(1_000_450)[0].modified_unix_seconds, Some(1_000_900));
    }

    #[test]
    fn shell_arguments_build_single_quoted_command() {
        let serial = fadb_domain::DeviceSerial::new("a").expect("valid");
        let arguments = shell_arguments(&serial, "test -e \"$1\"", &["fadb-files", "/a'b"]);
        assert_eq!(arguments.len(), 4);
        let expected = "sh -c 'test -e \"$1\"' 'fadb-files' '/a'\\''b'";
        assert_eq!(arguments[3].to_string_lossy(), expected);
    }

    fn listing_output(stdout: &[u8], exit_code: Option<i32>) -> process::ProcessOutput {
        process::ProcessOutput {
            stdout: stdout.to_vec(),
            stderr: Vec::new(),
            exit_code,
        }
    }

    #[test]
    fn missing_directory_is_a_path_error_not_an_empty_listing() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        // `LIST_SCRIPT` exits 23 before printing anything when the path is
        // missing; the panel must see a failure so it can fall back to `/`.
        let error = check_listing_output(&directory, &listing_output(b"", Some(23)))
            .expect_err("missing directory must fail");
        assert_eq!(error.code, ErrorCode::PathNotFound);
        assert_eq!(error.message_key, "file.list_not_directory");
        assert_eq!(error.detail, "/sdcard");
    }

    #[test]
    fn unreadable_directory_is_a_permission_error() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        let error = check_listing_output(&directory, &listing_output(b"", Some(24)))
            .expect_err("unreadable directory must fail");
        assert_eq!(error.code, ErrorCode::PermissionDenied);
        assert_eq!(error.message_key, "file.list_unreadable");
    }

    #[test]
    fn zero_exit_without_output_is_not_an_empty_directory() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        // Old platform-tools that do not report remote exit codes turn the
        // 23/24 exits into a silent success; no output at all still proves the
        // listing never ran.
        let error = check_listing_output(&directory, &listing_output(b"", Some(0)))
            .expect_err("silent listing must fail");
        assert_eq!(error.code, ErrorCode::AdbFailed);
        assert_eq!(error.message_key, "file.list_no_output");
        assert_eq!(
            check_listing_output(&directory, &listing_output(b"", None))
                .expect_err("missing exit code must fail")
                .message_key,
            "file.list_no_output"
        );
    }

    #[test]
    fn clock_only_output_is_a_valid_empty_directory() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        check_listing_output(&directory, &listing_output(b"t\x1c1690000000\0", Some(0)))
            .expect("an empty directory still carries the clock record");
    }

    #[test]
    fn generic_failure_keeps_the_command_message_key() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        // The device printed the clock record but still reported a failure:
        // that is a command error, not a silently empty directory.
        let error =
            check_listing_output(&directory, &listing_output(b"t\x1c1690000000\0", Some(1)))
                .expect_err("a nonzero exit must fail");
        assert_eq!(error.message_key, "file.list_failed");
        assert_eq!(error.code, ErrorCode::AdbFailed);
        assert_eq!(error.detail, "adb file command failed");
    }

    #[test]
    fn missing_printf_is_reported_as_an_unsupported_shell() {
        let directory = RemotePath::new("/sdcard").expect("valid path");
        let error = check_listing_output(&directory, &listing_output(b"", Some(25)))
            .expect_err("a shell without printf cannot list files");
        assert_eq!(error.code, ErrorCode::AdbFailed);
        assert_eq!(error.message_key, "file.list_unsupported_shell");
        assert_eq!(error.detail, "/sdcard");
    }

    #[test]
    fn parses_the_last_numeric_remote_size_token() {
        assert_eq!(parse_size_output(b"4096\n"), Some(4096));
        assert_eq!(parse_size_output(b"  2048  /sdcard/a b\n"), Some(2048));
        assert_eq!(parse_size_output(b"stat: permission denied\n"), None);
        assert_eq!(parse_size_output(b""), None);
    }

    #[test]
    fn existence_probe_uses_stdout_not_only_exit_status() {
        // Devices whose adb shell always exits 0 still need a reliable answer.
        assert_eq!(parse_exists_output(b"yes\r\n"), Some(true));
        assert_eq!(parse_exists_output(b"no\n"), Some(false));
        assert_eq!(parse_exists_output(b""), None);
        assert_eq!(parse_exists_output(b"error: device offline\n"), None);
    }

    #[test]
    fn ignores_stale_overwrite_size_before_reporting_progress() {
        // Replacing a 10-byte destination with a larger file: the first polls
        // still see the old 10 bytes and must not be reported as transferred.
        let mut previous = 10;
        let mut reset_seen = false;
        assert_eq!(observed_bytes(10, &mut previous, &mut reset_seen), None);
        assert_eq!(observed_bytes(4, &mut previous, &mut reset_seen), Some(4));
        assert_eq!(observed_bytes(8, &mut previous, &mut reset_seen), Some(8));
        assert_eq!(observed_bytes(8, &mut previous, &mut reset_seen), Some(8));

        // A new destination starts from zero and reports right away.
        let mut previous = 0;
        let mut reset_seen = true;
        assert_eq!(observed_bytes(0, &mut previous, &mut reset_seen), Some(0));
        assert_eq!(observed_bytes(3, &mut previous, &mut reset_seen), Some(3));
    }
}
