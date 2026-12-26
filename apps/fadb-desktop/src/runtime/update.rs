//! Update checking and staged self-update downloads.
//!
//! Kept apart from the rest of the runtime because the updater is the only
//! part that talks to external release services: the host policy, checksum
//! verification and download lifecycle can be exercised without an adb
//! server, a device or a GUI that pumps events.

use std::{path::PathBuf, time::Duration};

use eframe::egui;
use fadb_domain::{
    BackendEvent, BridgeError, ErrorCode, UpdateCheckOutcome, UpdateInfo, UpdateMirror,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use super::send_event;

/// Budget for one update check against each release API. Also bounds the
/// connect and stall phases of an update download (the download itself is
/// never total-timeout bound: a large binary on a slow link is legitimate).
const UPDATE_HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const GITHUB_RELEASES_API_URL: &str = "https://api.github.com/repos/yeqing17/fadb/releases/latest";
const GITEE_RELEASES_API_URL: &str =
    "https://gitee.com/api/v5/repos/yeqing_17/fadb/releases/latest";
const GITHUB_REPOSITORY: &str = "yeqing17/fadb";
const GITEE_REPOSITORY: &str = "yeqing_17/fadb";
/// Release-asset suffix identifying the bare executable this build can swap
/// itself with. `None` where no such asset is published (non-Windows builds):
/// the update flow then degrades to opening the release page.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const UPDATE_BINARY_SUFFIX: Option<&str> = Some("x86_64-pc-windows-msvc.exe");
#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
const UPDATE_BINARY_SUFFIX: Option<&str> = None;
/// Release-asset suffix of the `sha256sum` manifest covering the binaries.
const UPDATE_CHECKSUM_SUFFIX: &str = "SHA256SUMS.txt";
/// Minimum spacing between two update-download progress events.
const UPDATE_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Release hosts queried by the updater. Gitee is preferred when both hosts
/// advertise the same newest version; GitHub remains available as a mirror
/// and as the primary source whenever it has the newer release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReleaseSource {
    GitHub,
    Gitee,
}

impl ReleaseSource {
    fn release_page(self, tag: &str) -> String {
        let (host, repository) = match self {
            Self::GitHub => ("github.com", GITHUB_REPOSITORY),
            Self::Gitee => ("gitee.com", GITEE_REPOSITORY),
        };
        format!("https://{host}/{repository}/releases/tag/{tag}")
    }

    /// Descending sort key, so the domestic host wins an exact tie.
    fn domestic_preference(self) -> u8 {
        match self {
            Self::GitHub => 0,
            Self::Gitee => 1,
        }
    }
}

/// Maps a transport-level update failure onto the shared error taxonomy: a
/// stalled connect/read shows up as `TimedOut`, everything else stays an
/// internal update failure.
fn http_error(message_key: &'static str, error: &reqwest::Error) -> BridgeError {
    let code = if error.is_timeout() {
        ErrorCode::TimedOut
    } else {
        ErrorCode::Internal
    };
    BridgeError::new(code, message_key, error.to_string())
}

fn cancelled() -> BridgeError {
    BridgeError::new(
        ErrorCode::Cancelled,
        "update.cancelled",
        "cancelled by user",
    )
}

/// Query both release APIs concurrently and pick the best update they
/// advertise.
///
/// reqwest honors the OS proxy settings (environment variables and the system
/// configuration). A failure on one host is tolerated as long as the other
/// answers; only when both fail does the UI show a [`BridgeError`]. Both
/// `/releases/latest` endpoints already skip drafts and prereleases.
pub(super) async fn check_for_update() -> Result<UpdateCheckOutcome, BridgeError> {
    let failure = |error: reqwest::Error| http_error("update.check_failed", &error);
    let client = reqwest::Client::builder()
        .timeout(UPDATE_HTTP_TIMEOUT)
        .build()
        .map_err(failure)?;
    let (github, gitee) = tokio::join!(
        fetch_latest_release(&client, GITHUB_RELEASES_API_URL),
        fetch_latest_release(&client, GITEE_RELEASES_API_URL),
    );
    if let Err(error) = &github {
        warn!(source = "GitHub", %error, "update check failed for one source");
    }
    if let Err(error) = &gitee {
        warn!(source = "Gitee", %error, "update check failed for one source");
    }
    if let (Err(github_error), Err(gitee_error)) = (&github, &gitee) {
        let code = if github_error.is_timeout() && gitee_error.is_timeout() {
            ErrorCode::TimedOut
        } else {
            ErrorCode::Internal
        };
        return Err(BridgeError::new(
            code,
            "update.check_failed",
            format!("GitHub: {github_error}; Gitee: {gitee_error}"),
        ));
    }
    Ok(choose_update(
        github.as_ref().ok(),
        gitee.as_ref().ok(),
        env!("CARGO_PKG_VERSION"),
    ))
}

async fn fetch_latest_release(
    client: &reqwest::Client,
    url: &str,
) -> Result<LatestRelease, reqwest::Error> {
    // Both services reject or throttle requests without a User-Agent.
    client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            concat!("fadb/", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)?
        .json::<LatestRelease>()
        .await
}

/// Subset of the GitHub/Gitee release JSON the updater consumes. Gitee omits
/// `html_url` and asset sizes, so both default and are filled in by the
/// source-aware evaluation below.
#[derive(serde::Deserialize)]
struct LatestRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// One downloadable file attached to a release.
#[derive(serde::Deserialize)]
struct ReleaseAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    browser_download_url: String,
}

#[derive(Clone)]
struct ReleaseCandidate {
    source: ReleaseSource,
    version: semver::Version,
    info: UpdateInfo,
}

/// Compare one release against the running version. Unparseable tags and
/// releases that are not newer yield `None`, so a malformed or stale response
/// stays quiet rather than nagging.
fn evaluate_release(
    source: ReleaseSource,
    release: &LatestRelease,
    current: &str,
) -> Option<(semver::Version, UpdateInfo)> {
    let parse = |text: &str| {
        text.trim()
            .trim_start_matches(['v', 'V'])
            .parse::<semver::Version>()
            .ok()
    };
    let (Some(latest), Some(running)) = (parse(&release.tag_name), parse(current)) else {
        return None;
    };
    if latest <= running {
        return None;
    }
    let (binary, checksum) = select_update_assets(&release.assets, UPDATE_BINARY_SUFFIX);
    // The checksum is mandatory for an in-app update. A release missing it
    // (or missing the platform binary) remains usable through its page link.
    let (binary, checksum) = match (binary, checksum) {
        (Some(binary), Some(checksum)) => (Some(binary), Some(checksum)),
        _ => (None, None),
    };
    let page_url = if release.html_url.trim().is_empty() {
        source.release_page(&release.tag_name)
    } else {
        release.html_url.clone()
    };
    Some((
        latest.clone(),
        UpdateInfo {
            version: latest.to_string(),
            url: page_url,
            asset_url: binary.map(|asset| asset.browser_download_url.clone()),
            asset_size: binary.and_then(|asset| (asset.size > 0).then_some(asset.size)),
            checksum_url: checksum.map(|asset| asset.browser_download_url.clone()),
            mirrors: Vec::new(),
        },
    ))
}

/// Evaluate one release as if it were the only source. Kept as a small
/// wrapper for single-source tests and documentation.
#[cfg(test)]
fn evaluate_update(release: &LatestRelease, current: &str) -> UpdateCheckOutcome {
    evaluate_release(ReleaseSource::GitHub, release, current)
        .map_or(UpdateCheckOutcome::UpToDate, |(_, info)| {
            UpdateCheckOutcome::Available(info)
        })
}

/// Pick the highest version across the successful source responses. On an
/// exact version tie a source with an in-app binary wins, then Gitee wins over
/// GitHub. Any other source advertising the same version with a verifiable
/// binary becomes a fallback mirror for the chosen download.
fn choose_update(
    github: Option<&LatestRelease>,
    gitee: Option<&LatestRelease>,
    current: &str,
) -> UpdateCheckOutcome {
    let mut candidates: Vec<ReleaseCandidate> = Vec::new();
    for (source, release) in [
        (ReleaseSource::GitHub, github),
        (ReleaseSource::Gitee, gitee),
    ] {
        let Some(release) = release else {
            continue;
        };
        if let Some((version, info)) = evaluate_release(source, release, current) {
            candidates.push(ReleaseCandidate {
                source,
                version,
                info,
            });
        }
    }
    candidates.sort_by(|left, right| {
        right
            .version
            .cmp(&left.version)
            .then_with(|| {
                right
                    .info
                    .asset_url
                    .is_some()
                    .cmp(&left.info.asset_url.is_some())
            })
            .then_with(|| {
                right
                    .source
                    .domestic_preference()
                    .cmp(&left.source.domestic_preference())
            })
    });
    let Some(mut best) = candidates.first().cloned() else {
        return UpdateCheckOutcome::UpToDate;
    };
    for candidate in candidates.iter().skip(1) {
        if candidate.version != best.version {
            break;
        }
        if let (Some(asset_url), Some(checksum_url)) = (
            candidate.info.asset_url.as_ref(),
            candidate.info.checksum_url.as_ref(),
        ) {
            best.info.mirrors.push(UpdateMirror {
                asset_url: asset_url.clone(),
                asset_size: candidate.info.asset_size,
                checksum_url: checksum_url.clone(),
            });
        }
    }
    UpdateCheckOutcome::Available(best.info)
}

/// Pick the release assets this build can self-update from: the bare binary
/// whose name ends with `binary_suffix` (see [`UPDATE_BINARY_SUFFIX`]) plus
/// the checksum manifest. Without a binary there is nothing to verify, so
/// both come back `None` and the update flow degrades to a plain link.
fn select_update_assets<'a>(
    assets: &'a [ReleaseAsset],
    binary_suffix: Option<&str>,
) -> (Option<&'a ReleaseAsset>, Option<&'a ReleaseAsset>) {
    let Some(suffix) = binary_suffix else {
        return (None, None);
    };
    let binary = assets.iter().find(|asset| asset.name.ends_with(suffix));
    let checksum = binary.and_then(|_| {
        assets
            .iter()
            .find(|asset| asset.name.ends_with(UPDATE_CHECKSUM_SUFFIX))
    });
    (binary, checksum)
}

/// Pull the expected digest for `asset_name` out of a `sha256sum`-style
/// manifest (`<hash>  <name>` per line). Hash case is cosmetic, so the
/// returned digest is normalized to lowercase.
fn parse_checksums(manifest: &str, asset_name: &str) -> Option<String> {
    manifest.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let digest = fields.next()?;
        let name = fields.next()?;
        (name == asset_name && digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| digest.to_ascii_lowercase())
    })
}

/// `<exe>.download` scratch path: bytes land here until the checksum passes,
/// so a half-written binary is never mistaken for an update.
fn partial_download_path(exe: &std::path::Path) -> PathBuf {
    exe.with_extension("exe.download")
}

/// `<exe>.new` staging path the UI-triggered swap renames over the running
/// binary (Windows lets a running executable rename itself, not overwrite
/// itself, hence the two-step dance).
pub fn staged_update_path(exe: &std::path::Path) -> PathBuf {
    exe.with_extension("exe.new")
}

/// Tracks which update download attempt, if any, owns the backend's single
/// download slot.
///
/// A bare `Option<CancellationToken>` was not enough: a finished or failed
/// `download_update` never cancelled its token, so the slot stayed occupied
/// forever and later `DownloadUpdate` commands were silently dropped. Each
/// attempt now has an id and the spawned task reports it back when it ends;
/// only the attempt that is still current may release the slot. Cancelling
/// opens the slot for a replacement straight away, and a late completion
/// from the cancelled attempt is ignored.
#[derive(Debug, Default)]
pub(crate) struct UpdateDownloadSlot {
    active: Option<ActiveUpdateDownload>,
    next_id: u64,
}

#[derive(Debug)]
struct ActiveUpdateDownload {
    id: u64,
    token: CancellationToken,
}

impl UpdateDownloadSlot {
    /// Starts a new attempt unless one is still running. Returns the attempt
    /// id (used to release the slot) and the token that cancels it.
    pub(crate) fn begin(&mut self) -> Option<(u64, CancellationToken)> {
        if self
            .active
            .as_ref()
            .is_some_and(|active| !active.token.is_cancelled())
        {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let token = CancellationToken::new();
        self.active = Some(ActiveUpdateDownload {
            id,
            token: token.clone(),
        });
        Some((id, token))
    }

    /// Asks the current attempt to stop; the slot may be claimed again
    /// immediately.
    pub(crate) fn cancel(&mut self) {
        if let Some(active) = &self.active {
            active.token.cancel();
        }
    }

    /// Called when the attempt with this id has finished (either outcome).
    /// Completions of superseded attempts leave the current one untouched.
    pub(crate) fn complete(&mut self, id: u64) {
        if self.active.as_ref().is_some_and(|active| active.id == id) {
            self.active = None;
        }
    }
}

/// Download the binary advertised by `info` next to the running executable,
/// verify it against the release's checksum manifest, and stage it for the
/// UI-triggered swap. Progress is throttled to one event per
/// [`UPDATE_PROGRESS_INTERVAL`]; cancellation or any failure deletes the
/// partial file and is reported through `UpdateDownloadFinished`.
pub(super) async fn download_update(
    info: UpdateInfo,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
    cancel: CancellationToken,
) {
    let scratch = std::env::current_exe()
        .ok()
        .map(|exe| (partial_download_path(&exe), staged_update_path(&exe)));
    let outcome = match scratch.as_ref() {
        Some((partial, staging)) => {
            stream_update(&info, partial, staging, &events, &context, &cancel).await
        }
        None => Err(BridgeError::new(
            ErrorCode::Internal,
            "update.stage_failed",
            "cannot locate the running executable".to_owned(),
        )),
    };
    if outcome.is_err()
        && let Some((partial, _)) = &scratch
    {
        let _ = tokio::fs::remove_file(partial).await;
    }
    send_event(
        &events,
        &context,
        BackendEvent::UpdateDownloadFinished(outcome),
    )
    .await;
}

#[derive(Clone, Copy)]
struct UpdateDownloadLocation<'a> {
    asset_url: &'a str,
    asset_size: Option<u64>,
    checksum_url: &'a str,
}

/// Ordered download candidates: the chosen primary host first, then every
/// other host that publishes the same verifiable release.
fn update_download_locations(info: &UpdateInfo) -> Vec<UpdateDownloadLocation<'_>> {
    let mut locations = Vec::new();
    if let (Some(asset_url), Some(checksum_url)) =
        (info.asset_url.as_deref(), info.checksum_url.as_deref())
    {
        locations.push(UpdateDownloadLocation {
            asset_url,
            asset_size: info.asset_size,
            checksum_url,
        });
    }
    locations.extend(info.mirrors.iter().map(|mirror| UpdateDownloadLocation {
        asset_url: mirror.asset_url.as_str(),
        asset_size: mirror.asset_size,
        checksum_url: mirror.checksum_url.as_str(),
    }));
    locations
}

async fn stream_update(
    info: &UpdateInfo,
    partial: &std::path::Path,
    staging: &std::path::Path,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    cancel: &CancellationToken,
) -> Result<(), BridgeError> {
    fn fail(code: &str, detail: impl std::fmt::Display) -> BridgeError {
        BridgeError::new(ErrorCode::Internal, code, detail.to_string())
    }
    let locations = update_download_locations(info);
    if locations.is_empty() {
        return Err(fail(
            "update.download_failed",
            "release publishes no verifiable binary",
        ));
    }
    let user_agent = concat!("fadb/", env!("CARGO_PKG_VERSION"));
    let client = reqwest::Client::builder()
        // No total timeout: a large binary on a slow link is legitimate. The
        // connect phase and stalled reads are still bounded, and the user can
        // always cancel.
        .connect_timeout(UPDATE_HTTP_TIMEOUT)
        .read_timeout(UPDATE_HTTP_TIMEOUT)
        .build()
        .map_err(|error| http_error("update.download_failed", &error))?;
    let mut failures = Vec::new();
    let mut last_error = None;
    for (index, location) in locations.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        if index > 0 {
            // A previous host may have written part of the file before failing.
            // Truncate it on the next attempt and reset the progress bar.
            let _ = tokio::fs::remove_file(partial).await;
            send_event(
                events,
                context,
                BackendEvent::UpdateDownloadProgress {
                    received: 0,
                    total: location.asset_size,
                },
            )
            .await;
        }
        match stream_update_from_location(
            &client, user_agent, location, partial, staging, events, context, cancel,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(error) => {
                let _ = tokio::fs::remove_file(partial).await;
                if error.code == ErrorCode::Cancelled {
                    return Err(error);
                }
                warn!(
                    asset_url = location.asset_url,
                    detail = error.detail,
                    "update download source failed"
                );
                failures.push(format!("{}: {}", location.asset_url, error.detail));
                last_error = Some(error);
            }
        }
    }
    let mut error = last_error.unwrap_or_else(|| {
        fail(
            "update.download_failed",
            "release publishes no verifiable binary",
        )
    });
    error.detail = failures.join("; ");
    Err(error)
}

#[allow(clippy::too_many_arguments)]
async fn stream_update_from_location(
    client: &reqwest::Client,
    user_agent: &str,
    location: &UpdateDownloadLocation<'_>,
    partial: &std::path::Path,
    staging: &std::path::Path,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    cancel: &CancellationToken,
) -> Result<(), BridgeError> {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    use tokio::io::AsyncWriteExt as _;

    fn fail(code: &str, detail: impl std::fmt::Display) -> BridgeError {
        BridgeError::new(ErrorCode::Internal, code, detail.to_string())
    }
    let mut download = client
        .get(location.asset_url)
        .header(reqwest::header::USER_AGENT, user_agent)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| http_error("update.download_failed", &error))?;
    // Gitee's release API does not publish asset sizes. In that case the
    // Content-Length on this download response still gives a determinate bar.
    let total = download.content_length().or(location.asset_size);
    let mut file = tokio::fs::File::create(partial)
        .await
        .map_err(|error| fail("update.stage_failed", error))?;
    let mut hasher = sha2::Sha256::new();
    let mut received: u64 = 0;
    let mut last_progress = std::time::Instant::now();
    loop {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let Some(chunk) = download
            .chunk()
            .await
            .map_err(|error| http_error("update.download_failed", &error))?
        else {
            break;
        };
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|error| fail("update.stage_failed", error))?;
        received += chunk.len() as u64;
        if last_progress.elapsed() >= UPDATE_PROGRESS_INTERVAL {
            last_progress = std::time::Instant::now();
            send_event(
                events,
                context,
                BackendEvent::UpdateDownloadProgress { received, total },
            )
            .await;
        }
    }
    file.flush()
        .await
        .map_err(|error| fail("update.stage_failed", error))?;
    drop(file);

    // The manifest is fetched after the body so a long download never holds a
    // second connection open.
    let manifest = client
        .get(location.checksum_url)
        .header(reqwest::header::USER_AGENT, user_agent)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| http_error("update.checksum_failed", &error))?
        .text()
        .await
        .map_err(|error| http_error("update.checksum_failed", &error))?;
    let expected = parse_checksums(
        &manifest,
        location.asset_url.rsplit('/').next().unwrap_or_default(),
    )
    .ok_or_else(|| {
        fail(
            "update.checksum_failed",
            "manifest has no entry for the downloaded asset",
        )
    })?;
    let actual = hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err(fail(
            "update.checksum_failed",
            "downloaded file does not match the published checksum",
        ));
    }
    tokio::fs::rename(partial, staging)
        .await
        .map_err(|error| fail("update.stage_failed", error))
}

#[cfg(test)]
mod update_check_tests {
    use super::{
        LatestRelease, ReleaseAsset, ReleaseSource, choose_update, evaluate_release,
        evaluate_update, parse_checksums, select_update_assets, update_download_locations,
    };
    use fadb_domain::{UpdateCheckOutcome, UpdateInfo, UpdateMirror};

    fn release(tag: &str, assets: Vec<ReleaseAsset>) -> LatestRelease {
        LatestRelease {
            tag_name: tag.to_owned(),
            html_url: format!("https://github.com/yeqing17/fadb/releases/tag/{tag}"),
            assets,
        }
    }

    fn asset(name: &str) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_owned(),
            size: 1024,
            browser_download_url: format!(
                "https://github.com/yeqing17/fadb/releases/download/x/{name}"
            ),
        }
    }

    fn windows_assets() -> Vec<ReleaseAsset> {
        vec![
            asset("fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.zip"),
            asset("fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.exe"),
            asset("fadb-desktop-v0.9.0-SHA256SUMS.txt"),
        ]
    }

    /// Shape of a Gitee release: no html_url and no advertised asset sizes.
    fn gitee_release(tag: &str) -> LatestRelease {
        let names = [
            "fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.zip",
            "fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.exe",
            "fadb-desktop-v0.9.0-SHA256SUMS.txt",
        ];
        let assets = names
            .into_iter()
            .map(|name| ReleaseAsset {
                name: name.to_owned(),
                size: 0,
                browser_download_url: format!(
                    "https://gitee.com/yeqing_17/fadb/releases/download/x/{name}"
                ),
            })
            .collect();
        LatestRelease {
            tag_name: tag.to_owned(),
            html_url: String::new(),
            assets,
        }
    }

    #[test]
    fn newer_release_is_available_with_or_without_v_prefix() {
        let outcome = evaluate_update(&release("v0.9.0", windows_assets()), "0.8.8");
        let UpdateCheckOutcome::Available(info) = &outcome else {
            panic!("a newer release must be reported as available");
        };
        assert_eq!(info.version, "0.9.0");
        assert_eq!(
            info.url,
            "https://github.com/yeqing17/fadb/releases/tag/v0.9.0"
        );
        // With no assets at all the advertisement degrades to a bare link on
        // every platform, so the whole struct is comparable here.
        assert_eq!(
            evaluate_update(&release("0.9.0", Vec::new()), "0.8.8"),
            UpdateCheckOutcome::Available(UpdateInfo {
                version: "0.9.0".to_owned(),
                url: "https://github.com/yeqing17/fadb/releases/tag/0.9.0".to_owned(),
                asset_url: None,
                asset_size: None,
                checksum_url: None,
                mirrors: Vec::new(),
            })
        );
    }

    #[test]
    fn same_version_prefers_gitee_and_keeps_github_as_a_mirror() {
        let github = release("v0.9.0", windows_assets());
        let gitee = gitee_release("v0.9.0");
        let UpdateCheckOutcome::Available(info) =
            choose_update(Some(&github), Some(&gitee), "0.8.8")
        else {
            panic!("a newer release must be reported as available");
        };
        assert_eq!(
            info.url,
            "https://gitee.com/yeqing_17/fadb/releases/tag/v0.9.0"
        );
        assert_eq!(
            info.asset_url.as_deref(),
            Some(
                "https://gitee.com/yeqing_17/fadb/releases/download/x/fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.exe"
            )
        );
        assert_eq!(
            info.checksum_url.as_deref(),
            Some(
                "https://gitee.com/yeqing_17/fadb/releases/download/x/fadb-desktop-v0.9.0-SHA256SUMS.txt"
            )
        );
        // Gitee's API omits sizes, so the download's Content-Length is used
        // later and the stored hint stays absent instead of becoming Some(0).
        assert_eq!(info.asset_size, None);
        assert_eq!(
            info.mirrors,
            vec![UpdateMirror {
                asset_url: "https://github.com/yeqing17/fadb/releases/download/x/fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.exe".to_owned(),
                asset_size: Some(1024),
                checksum_url: "https://github.com/yeqing17/fadb/releases/download/x/fadb-desktop-v0.9.0-SHA256SUMS.txt".to_owned(),
            }]
        );
        let locations = update_download_locations(&info);
        assert_eq!(locations.len(), 2);
        assert!(locations[0].asset_url.starts_with("https://gitee.com/"));
        assert!(locations[1].asset_url.starts_with("https://github.com/"));
    }

    #[test]
    fn newer_release_wins_even_when_the_other_host_is_preferred() {
        let github = release("v0.9.1", windows_assets());
        let gitee = gitee_release("v0.9.0");
        let UpdateCheckOutcome::Available(info) =
            choose_update(Some(&github), Some(&gitee), "0.8.8")
        else {
            panic!("a newer release must be reported as available");
        };
        assert_eq!(
            info.url,
            "https://github.com/yeqing17/fadb/releases/tag/v0.9.1"
        );
        assert!(
            info.asset_url
                .as_deref()
                .unwrap()
                .starts_with("https://github.com/")
        );
        // An older Gitee release is not a valid mirror for this newer version.
        assert!(info.mirrors.is_empty());
    }

    #[test]
    fn gitee_alone_is_enough_when_github_is_unreachable() {
        let gitee = gitee_release("v0.9.0");
        let UpdateCheckOutcome::Available(info) = choose_update(None, Some(&gitee), "0.8.8") else {
            panic!("Gitee alone must be able to advertise an update");
        };
        assert_eq!(info.version, "0.9.0");
        assert!(info.asset_url.is_some());
        assert!(info.mirrors.is_empty());
    }

    #[test]
    fn same_version_prefers_the_host_that_can_offer_an_in_app_download() {
        let github = release("v0.9.0", windows_assets());
        let gitee = gitee_release("v0.9.0");
        let gitee_link_only = LatestRelease {
            assets: Vec::new(),
            ..gitee
        };
        let UpdateCheckOutcome::Available(info) =
            choose_update(Some(&github), Some(&gitee_link_only), "0.8.8")
        else {
            panic!("a newer release must be reported as available");
        };
        assert!(
            info.asset_url
                .as_deref()
                .unwrap()
                .starts_with("https://github.com/")
        );
        assert_eq!(
            info.url,
            "https://github.com/yeqing17/fadb/releases/tag/v0.9.0"
        );
        assert!(info.mirrors.is_empty());
    }

    #[test]
    fn gitee_evaluation_supplies_a_release_page_and_requires_a_verifiable_binary() {
        let gitee = gitee_release("0.9.0");
        let (version, info) =
            evaluate_release(ReleaseSource::Gitee, &gitee, "0.8.8").expect("newer release");
        assert_eq!(version.to_string(), "0.9.0");
        assert_eq!(
            info.url,
            "https://gitee.com/yeqing_17/fadb/releases/tag/0.9.0"
        );
        let mut missing_manifest = gitee_release("v0.9.0");
        missing_manifest
            .assets
            .retain(|asset| !asset.name.ends_with("SHA256SUMS.txt"));
        let (_, info) = evaluate_release(ReleaseSource::Gitee, &missing_manifest, "0.8.8")
            .expect("newer release");
        assert!(info.asset_url.is_none());
        assert!(info.checksum_url.is_none());
        assert!(info.mirrors.is_empty());
    }

    #[test]
    fn no_successful_newer_candidate_is_up_to_date() {
        let old = release("v0.8.7", windows_assets());
        assert_eq!(
            choose_update(Some(&old), None, "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
        assert_eq!(
            choose_update(None, None, "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
    }

    #[test]
    fn equal_or_older_releases_stay_quiet() {
        assert_eq!(
            evaluate_update(&release("v0.8.8", windows_assets()), "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
        assert_eq!(
            evaluate_update(&release("v0.8.7", Vec::new()), "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
    }

    #[test]
    fn unparseable_tags_stay_quiet() {
        assert_eq!(
            evaluate_update(&release("", Vec::new()), "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
        assert_eq!(
            evaluate_update(&release("not-a-version", Vec::new()), "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
        assert_eq!(
            evaluate_update(&release("0.8", Vec::new()), "0.8.8"),
            UpdateCheckOutcome::UpToDate
        );
    }

    #[test]
    fn release_without_a_matching_binary_advertises_link_only() {
        // The zip never matches the bare-executable suffix, so even on the
        // platform that publishes exe assets no download may be offered here.
        let zip_only = vec![asset("fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.zip")];
        let outcome = evaluate_update(&release("v0.9.0", zip_only), "0.8.8");
        let UpdateCheckOutcome::Available(info) = outcome else {
            panic!("a newer release must be reported as available");
        };
        assert!(info.asset_url.is_none());
        assert!(info.checksum_url.is_none());
        assert_eq!(info.version, "0.9.0");
    }

    #[test]
    fn binary_and_checksum_assets_are_selected_by_suffix() {
        let assets = windows_assets();
        let (binary, checksum) = select_update_assets(&assets, Some("x86_64-pc-windows-msvc.exe"));
        assert_eq!(
            binary.map(|asset| asset.name.as_str()),
            Some("fadb-desktop-v0.9.0-x86_64-pc-windows-msvc.exe")
        );
        assert_eq!(
            checksum.map(|asset| asset.name.as_str()),
            Some("fadb-desktop-v0.9.0-SHA256SUMS.txt")
        );
        // A platform with no published binary gets nothing at all.
        let (binary, checksum) = select_update_assets(&assets, None);
        assert!(binary.is_none() && checksum.is_none());
    }

    #[test]
    fn checksum_lookup_is_case_insensitive_and_name_scoped() {
        let manifest = format!(
            "{}  fadb-desktop.zip\n{}  fadb-desktop.exe\n",
            "a".repeat(64),
            "B".repeat(64),
        );
        assert_eq!(
            parse_checksums(&manifest, "fadb-desktop.exe"),
            Some("b".repeat(64))
        );
        assert_eq!(
            parse_checksums(&manifest, "fadb-desktop.zip"),
            Some("a".repeat(64))
        );
        assert_eq!(parse_checksums(&manifest, "missing.exe"), None);
        assert_eq!(
            parse_checksums("not a checksum line", "fadb-desktop.exe"),
            None
        );
    }
}

#[cfg(test)]
mod download_slot_tests {
    use super::UpdateDownloadSlot;

    #[test]
    fn a_finished_download_releases_the_slot_for_the_next_attempt() {
        let mut slot = UpdateDownloadSlot::default();
        let (first, _) = slot.begin().expect("the first attempt may start");
        assert!(
            slot.begin().is_none(),
            "a download already in flight must not be replaced"
        );
        slot.complete(first);
        let (second, _) = slot
            .begin()
            .expect("a finished download must not block the next one");
        assert_ne!(first, second);
    }

    #[test]
    fn a_cancelled_attempt_yields_the_slot_but_its_late_completion_is_ignored() {
        let mut slot = UpdateDownloadSlot::default();
        let (cancelled, token) = slot.begin().expect("the first attempt may start");
        slot.cancel();
        assert!(token.is_cancelled());
        let (replacement, _) = slot
            .begin()
            .expect("a cancelled download must not block a new one");
        assert_ne!(cancelled, replacement);
        slot.complete(cancelled);
        assert!(
            slot.begin().is_none(),
            "the cancelled attempt must not release the replacement's slot"
        );
        slot.complete(replacement);
        assert!(
            slot.begin().is_some(),
            "completing the replacement frees the slot again"
        );
    }
}

#[cfg(test)]
mod update_error_tests {
    use super::{http_error, stream_update};
    use eframe::egui;
    use fadb_domain::{ErrorCode, UpdateInfo};
    use tokio_util::sync::CancellationToken;

    fn available_update(asset_url: &str) -> UpdateInfo {
        UpdateInfo {
            version: "9.9.9".to_owned(),
            url: "https://example.invalid/releases/tag/v9.9.9".to_owned(),
            asset_url: Some(asset_url.to_owned()),
            asset_size: None,
            checksum_url: Some("https://example.invalid/SHA256SUMS.txt".to_owned()),
            mirrors: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_cancelled_download_is_reported_as_cancelled() {
        let (events, _receiver) = tokio::sync::mpsc::channel(4);
        let context = egui::Context::default();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let error = stream_update(
            &available_update("https://example.invalid/fadb.exe"),
            std::path::Path::new("fadb.exe.download"),
            std::path::Path::new("fadb.exe.new"),
            &events,
            &context,
            &cancel,
        )
        .await
        .expect_err("a cancelled download must fail");
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(error.message_key, "update.cancelled");
    }

    #[tokio::test]
    async fn a_stalled_request_is_classified_as_timed_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local listener");
        let address = listener.local_addr().expect("listener address");
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.expect("accept connection");
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_millis(50))
            .build()
            .expect("build client");
        let error = client
            .get(format!("http://{address}/fadb.exe"))
            .send()
            .await
            .expect_err("a stalled request must time out");
        let classified = http_error("update.download_failed", &error);
        assert_eq!(classified.code, ErrorCode::TimedOut);
        assert_eq!(classified.message_key, "update.download_failed");
        server.abort();
    }
}
