use std::{
    collections::HashMap,
    io::Cursor,
    path::PathBuf,
    sync::{Arc, RwLock},
    thread,
    time::Duration,
};

use eframe::egui;
use fadb_adb::{
    AdbLocator, AdbTransport, ProcessAdbTransport, ShellSessionHandle, TransferProgressCallback,
};
use fadb_device::DeviceRegistry;
use fadb_domain::{
    ApplicationAction, ApplicationSnapshot, BackendCommand, BackendEvent, BridgeError,
    DeviceSerial, DeviceTarget, ErrorCode, FileTransferDirection, FileTransferSummary,
    LogcatSessionId, OperationId, OverwritePolicy, PackageName, PerformanceSnapshot,
    ProcessSnapshot, RawScreenshotPng, RemoteFileMutationKind, RemoteFileMutationSummary,
    RemotePath, ScreenshotData, ScreenshotFormat, ScreenshotImage, ShellSessionId, ShellSize,
    UpdateCheckOutcome, UpdateInfo, UpdateMirror, WebViewPage,
};
use fadb_scrcpy::decoder::{RgbaFrame, VideoDecoder};
use fadb_scrcpy::{
    ScrcpySessionPlan, recorder as scrcpy_recorder, server as scrcpy_server,
    session as scrcpy_session, session::SessionError,
};
use fadb_test_support::FakeAdbTransport;
use futures_util::StreamExt;
use tokio::{runtime::Builder, sync::mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

const CHANNEL_CAPACITY: usize = 64;
const MAX_SHELL_OUTPUT_BATCH_CHUNKS: usize = 8;
const SHELL_OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(8);
const MAX_SCREENSHOT_DIMENSION: u32 = 8192;
const MAX_SCREENSHOT_PIXELS: u64 = 16_777_216;
const DEVTOOLS_HTTP_TIMEOUT: Duration = Duration::from_secs(4);
/// Total budget for the scrcpy server to come up and announce its video
/// stream through the forward tunnel.
const MIRROR_SERVER_TIMEOUT: Duration = Duration::from_secs(15);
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
/// One local connect attempt against adb's forward listener.
const MIRROR_CONNECT_ATTEMPT: Duration = Duration::from_secs(1);
/// Pause between connect attempts while the server is still booting.
const MIRROR_CONNECT_RETRY: Duration = Duration::from_millis(150);
/// Tail of the server shell output kept for surfacing startup failures.
const MIRROR_SERVER_LOG_TAIL: usize = 2_000;
/// Background device-list poll. Keeps the device manager and the top-bar
/// selector accurate without a manual refresh: unplugged devices and dropped
/// network endpoints disappear within one interval instead of lingering as
/// stale rows. `adb devices` is a single cheap process call.
const DEVICE_POLL_INTERVAL: Duration = Duration::from_secs(3);

struct ActiveShell {
    handle: ShellSessionHandle,
}

/// The latest decoded mirror frame plus a monotonic counter the UI diffs to
/// detect new frames; frames never travel through the event channel.
#[derive(Default)]
pub struct MirrorFrameBuffer {
    pub frame: Option<Arc<RgbaFrame>>,
    pub decoded: u64,
}

struct ActiveMirror {
    cancellation: CancellationToken,
    /// `Some(path)` while a recording was requested. The session's packet
    /// loop owns the actual recorder and polls this flag between packets;
    /// the file is written and announced by the session task.
    recording: Arc<std::sync::Mutex<Option<PathBuf>>>,
}

struct ActiveTransfer {
    target: DeviceTarget,
    cancellation: CancellationToken,
}

#[derive(Clone)]
struct ShellEventContext {
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
    inputs: Arc<RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>>,
}

enum FileTaskResult {
    Transfer {
        request_id: OperationId,
        target: DeviceTarget,
        result: Result<FileTransferSummary, BridgeError>,
    },
    Mutation {
        request_id: OperationId,
        target: DeviceTarget,
        result: Result<RemoteFileMutationSummary, BridgeError>,
    },
}

pub struct RuntimeBridge {
    command_tx: mpsc::Sender<BackendCommand>,
    shell_inputs: Arc<RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>>,
    event_rx: mpsc::Receiver<BackendEvent>,
    context: egui::Context,
    mirror_frames: Arc<std::sync::Mutex<MirrorFrameBuffer>>,
}

impl RuntimeBridge {
    pub fn spawn(context: egui::Context) -> Self {
        let (command_tx, command_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (event_tx, event_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let shell_inputs = Arc::new(RwLock::new(HashMap::new()));
        let mirror_frames = Arc::new(std::sync::Mutex::new(MirrorFrameBuffer::default()));

        let backend_context = context.clone();
        let backend_shell_inputs = Arc::clone(&shell_inputs);
        let backend_mirror_frames = Arc::clone(&mirror_frames);
        thread::Builder::new()
            .name("fadb-backend".to_owned())
            .spawn(move || {
                let runtime = Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("Tokio runtime must initialize");
                runtime.block_on(run_backend(
                    command_rx,
                    event_tx,
                    backend_context,
                    backend_shell_inputs,
                    backend_mirror_frames,
                ));
            })
            .expect("backend thread must start");

        Self {
            command_tx,
            shell_inputs,
            event_rx,
            context,
            mirror_frames,
        }
    }

    /// Shared mirror frame buffer written by the backend and read by the
    /// mirror panel on every repaint.
    pub fn mirror_frames(&self) -> Arc<std::sync::Mutex<MirrorFrameBuffer>> {
        Arc::clone(&self.mirror_frames)
    }

    pub fn try_send(&self, command: BackendCommand) -> Result<(), BridgeError> {
        if let BackendCommand::WriteShell { session_id, input } = command {
            let inputs = self.shell_inputs.read().map_err(|error| {
                BridgeError::new(
                    ErrorCode::Internal,
                    "runtime.shell_registry_unavailable",
                    error.to_string(),
                )
            })?;
            let input_tx = inputs.get(&session_id).ok_or_else(|| {
                BridgeError::new(
                    ErrorCode::InvalidInput,
                    "shell.session_not_found",
                    session_id.to_string(),
                )
            })?;
            return input_tx.try_send(input.into_bytes()).map_err(|error| {
                BridgeError::new(
                    ErrorCode::OutputLimit,
                    "shell.input_queue_full",
                    error.to_string(),
                )
            });
        }

        self.command_tx.try_send(command).map_err(|error| {
            BridgeError::new(
                ErrorCode::Internal,
                "runtime.command_queue_full",
                error.to_string(),
            )
        })
    }

    pub fn context(&self) -> egui::Context {
        self.context.clone()
    }

    pub fn drain(&mut self) -> Vec<BackendEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            events.push(event);
        }
        events
    }
}

#[allow(clippy::too_many_lines)]
async fn run_backend(
    mut commands: mpsc::Receiver<BackendCommand>,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
    shell_inputs: Arc<RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>>,
    mirror_frames: Arc<std::sync::Mutex<MirrorFrameBuffer>>,
) {
    let transport = initialize_transport(&events, &context).await;
    let mut ai_provider = initialize_ai(&events, &context).await;
    let mut registry = DeviceRegistry::default();
    let mut shells = HashMap::<ShellSessionId, ActiveShell>::new();
    let mut logcats = HashMap::<LogcatSessionId, ShellSessionHandle>::new();
    let webview_forwards = Arc::new(std::sync::Mutex::new(Vec::<u16>::new()));
    let mut mirror: Option<ActiveMirror> = None;
    let mut transfers = HashMap::<OperationId, ActiveTransfer>::new();
    // Token of the in-flight update download; `None` (or a cancelled token)
    // means a new `DownloadUpdate` may spawn one.
    let mut update_download: Option<CancellationToken> = None;
    let shell_event_context = ShellEventContext {
        events: events.clone(),
        context: context.clone(),
        inputs: shell_inputs,
    };
    let (file_result_tx, mut file_result_rx) = mpsc::channel(CHANNEL_CAPACITY);
    let _ = refresh_devices(&transport, &mut registry, &events, &context, false).await;
    cancel_stale_transfers(&registry, &transfers);
    // Background discovery: `interval` yields immediately on the first tick,
    // but the startup refresh above already ran, so consume it here and only
    // poll after a full interval.
    let mut device_poll = tokio::time::interval(DEVICE_POLL_INTERVAL);
    device_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    device_poll.tick().await;

    loop {
        tokio::select! {
            result = file_result_rx.recv() => {
                if let Some(result) = result {
                    finish_file_task(result, &mut transfers, &events, &context).await;
                }
            }
            _ = device_poll.tick() => {
                // Failures stay quiet: a missing adb already surfaced at
                // startup, and repeating the same error every few seconds
                // would bury the content under a permanent error card.
                if refresh_devices(&transport, &mut registry, &events, &context, false)
                    .await
                    .is_ok()
                {
                    cancel_stale_transfers(&registry, &transfers);
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { break };
                match command {
                    BackendCommand::RefreshDevices => {
                        let _ =
                            refresh_devices(&transport, &mut registry, &events, &context, true)
                                .await;
                        cancel_stale_transfers(&registry, &transfers);
                    }
                    BackendCommand::PairDevice {
                        request_id,
                        host,
                        port,
                        code,
                    } => {
                        pair_device(
                            transport.as_ref(),
                            request_id,
                            host,
                            port,
                            code,
                            &events,
                            &context,
                        )
                        .await;
                    }
                    BackendCommand::EnableTcpIp {
                        request_id,
                        serial,
                        port,
                    } => {
                        enable_tcpip(transport.as_ref(), request_id, serial, port, &events, &context)
                            .await;
                    }
                    BackendCommand::ListMdnsServices => {
                        list_mdns_services(transport.as_ref(), &events, &context).await;
                    }
                    BackendCommand::StartMirror {
                        request_id,
                        target,
                        max_size,
                        video_bit_rate,
                    } => {
                        start_mirror(
                            Arc::clone(&transport),
                            &registry,
                            &mut mirror,
                            Arc::clone(&mirror_frames),
                            request_id,
                            target,
                            max_size,
                            video_bit_rate,
                            &events,
                            &context,
                        )
                        .await;
                    }
                    BackendCommand::StopMirror => {
                        stop_mirror(&mut mirror);
                    }
                    BackendCommand::StartMirrorRecording => {
                        start_mirror_recording(mirror.as_ref(), &events, &context).await;
                    }
                    BackendCommand::StopMirrorRecording => {
                        if let Some(active) = mirror.as_ref()
                            && let Ok(mut wanted) = active.recording.lock()
                        {
                            // The session finalizes the file on the next
                            // packet (or at session end) and reports it.
                            *wanted = None;
                        }
                    }
                    BackendCommand::SendKeyEvent { target, keycode } => {
                        send_key_event(
                            transport.as_ref(),
                            &registry,
                            target,
                            keycode,
                            &events,
                            &context,
                        )
                        .await;
                    }
                    BackendCommand::CheckForUpdates => {
                        let outcome = check_for_update().await;
                        send_event(&events, &context, BackendEvent::UpdateChecked(outcome)).await;
                    }
                    BackendCommand::DownloadUpdate(info) => {
                        // One download at a time; a request while one is
                        // already running is dropped rather than queued.
                        if update_download
                            .as_ref()
                            .is_none_or(CancellationToken::is_cancelled)
                        {
                            let token = CancellationToken::new();
                            update_download = Some(token.clone());
                            tokio::spawn(download_update(
                                info,
                                events.clone(),
                                context.clone(),
                                token,
                            ));
                        }
                    }
                    BackendCommand::CancelUpdateDownload => {
                        if let Some(token) = &update_download {
                            token.cancel();
                        }
                    }
                    BackendCommand::DisconnectDevice(endpoint) => {
                        match transport.disconnect_endpoint(&endpoint).await {
                            Ok(_) => {
                                if refresh_devices(
                                    &transport,
                                    &mut registry,
                                    &events,
                                    &context,
                                    false,
                                )
                                .await
                                .is_ok()
                                {
                                    cancel_stale_transfers(&registry, &transfers);
                                }
                            }
                            Err(error) => {
                                send_event(
                                    &events,
                                    &context,
                                    BackendEvent::OperationFailed(error),
                                )
                                .await;
                            }
                        }
                    }
                    BackendCommand::ConnectDevice(endpoint) => {
                        send_event(
                            &events,
                            &context,
                            BackendEvent::AdbConnecting(endpoint.clone()),
                        )
                        .await;
                        match transport.connect_endpoint(&endpoint).await {
                            Ok(_) => {
                                if refresh_devices(
                                    &transport,
                                    &mut registry,
                                    &events,
                                    &context,
                                    false,
                                )
                                .await
                                .is_ok()
                                {
                                    cancel_stale_transfers(&registry, &transfers);
                                    send_event(
                                        &events,
                                        &context,
                                        BackendEvent::AdbConnected(endpoint),
                                    )
                                    .await;
                                } else {
                                    send_event(
                                        &events,
                                        &context,
                                        BackendEvent::AdbConnectFailed {
                                            endpoint,
                                            error: BridgeError::new(
                                                ErrorCode::AdbFailed,
                                                "adb.devices.refresh_failed",
                                                "ADB connected but device discovery failed",
                                            ),
                                        },
                                    )
                                    .await;
                                }
                            }
                            Err(error) => {
                                send_event(
                                    &events,
                                    &context,
                                    BackendEvent::AdbConnectFailed { endpoint, error },
                                )
                                .await;
                            }
                        }
                    }
                    BackendCommand::SelectDevice(serial) => {
                        match registry.select(serial.clone()) {
                            Ok(snapshot) => send_event(&events, &context, BackendEvent::DevicesChanged(snapshot)).await,
                            Err(error) => send_event(&events, &context, BackendEvent::OperationFailed(error)).await,
                        }
                        // The list update reaches the UI immediately; the
                        // overview is fetched on a task so a slow device does
                        // not hold up the next switch.
                        if let Some(serial) = serial
                            && let Some(generation) = registry.generation(&serial)
                        {
                            spawn_overview_load(
                                Arc::clone(&transport),
                                DeviceTarget::new(serial, generation),
                                events.clone(),
                                context.clone(),
                            );
                        }
                    }
                    BackendCommand::LoadOverview(serial) => {
                        if let Some(generation) = registry.generation(&serial) {
                            spawn_overview_load(
                                Arc::clone(&transport),
                                DeviceTarget::new(serial, generation),
                                events.clone(),
                                context.clone(),
                            );
                        }
                    }
                    BackendCommand::LoadProcesses(target) => {
                        load_processes(transport.as_ref(), &registry, target, &events, &context)
                            .await;
                    }
                    BackendCommand::LoadPerformance(target) => {
                        load_performance(transport.as_ref(), &registry, target, &events, &context)
                            .await;
                    }
                    BackendCommand::LoadApplications(target) => {
                        load_applications(transport.as_ref(), &registry, target, &events, &context)
                            .await;
                    }
                    BackendCommand::LoadApplicationDetails { request_id, target, package } => {
                        load_application_details(
                            transport.as_ref(),
                            &registry,
                            request_id,
                            target,
                            package,
                            &events,
                            &context,
                        )
                        .await;
                    }
                    BackendCommand::LoadApplicationMetadata { target, packages } => {
                        load_application_metadata(
                            transport.as_ref(),
                            &registry,
                            target,
                            packages,
                            &events,
                            &context,
                        )
                        .await;
                    }
                    BackendCommand::RunApplicationAction { request_id, action, target, package } => {
                        run_application_action(
                            transport.as_ref(),
                            &registry,
                            request_id,
                            action,
                            target,
                            package,
                            &events,
                            &context,
                        )
                        .await;
                    }
                    BackendCommand::OpenShell { target, session_id, size } => {
                        open_shell(
                            transport.clone(),
                            &registry,
                            &mut shells,
                            target,
                            session_id,
                            size,
                            shell_event_context.clone(),
                        ).await;
                    }
                    BackendCommand::WriteShell { session_id, .. } => {
                        send_event(&events, &context, BackendEvent::ShellFailed {
                            session_id,
                            error: BridgeError::new(
                                ErrorCode::Internal,
                                "shell.input_routing_failed",
                                "shell input reached the control queue",
                            ),
                        }).await;
                    }
                    BackendCommand::ResizeShell { session_id: _, size: _ } => {
                        // Native shell-v2 resize is a later transport milestone.
                    }
                    BackendCommand::CloseShell(session_id) => {
                        remove_shell_input(&shell_event_context.inputs, session_id);
                        if let Some(shell) = shells.remove(&session_id) {
                            tokio::spawn(async move { let _result = shell.handle.close().await; });
                        }
                    }
                    BackendCommand::CaptureScreenshot { request_id, target, format } => {
                        capture_screenshot(
                            transport.clone(),
                            &registry,
                            request_id,
                            target,
                            format,
                            events.clone(),
                            context.clone(),
                        ).await;
                    }
                    BackendCommand::SendAiChat { request_id, prompt } => {
                        run_ai_chat(
                            ai_provider.clone(),
                            request_id,
                            prompt,
                            events.clone(),
                            context.clone(),
                        ).await;
                    }
                    BackendCommand::ConfigureAi(settings) => {
                        configure_ai(&mut ai_provider, settings, &events, &context).await;
                    }
                    BackendCommand::ListDirectory { request_id, target, path } => {
                        list_directory(transport.as_ref(), &registry, request_id, target, path, &events, &context).await;
                    }
                    BackendCommand::UploadFile { request_id, target, local_path, remote_path, overwrite } => {
                        start_transfer(transport.clone(), &registry, &mut transfers, file_result_tx.clone(), request_id, target, local_path, remote_path, overwrite, true, &events, &context).await;
                    }
                    BackendCommand::DownloadFile { request_id, target, remote_path, local_path, overwrite } => {
                        start_transfer(transport.clone(), &registry, &mut transfers, file_result_tx.clone(), request_id, target, local_path, remote_path, overwrite, false, &events, &context).await;
                    }
                    BackendCommand::CancelFileOperation(request_id) => {
                        if let Some(active) = transfers.get(&request_id) {
                            active.cancellation.cancel();
                        }
                    }
                    BackendCommand::CreateDirectory { request_id, target, path } => {
                        start_mutation(transport.clone(), &registry, file_result_tx.clone(), request_id, target, RemoteFileMutationKind::CreateDirectory, path, None, true).await;
                    }
                    BackendCommand::RenameRemoteEntry { request_id, target, source, destination } => {
                        start_mutation(transport.clone(), &registry, file_result_tx.clone(), request_id, target, RemoteFileMutationKind::Rename, source, Some(destination), true).await;
                    }
                    BackendCommand::DeleteRemoteFile { request_id, target, path, confirmed } => {
                        start_mutation(transport.clone(), &registry, file_result_tx.clone(), request_id, target, RemoteFileMutationKind::DeleteFile, path, None, confirmed).await;
                    }
                    BackendCommand::StartLogcat { target, session_id } => {
                        start_logcat_session(
                            transport.clone(),
                            &registry,
                            &mut logcats,
                            target,
                            session_id,
                            shell_event_context.clone(),
                        )
                        .await;
                    }
                    BackendCommand::StopLogcat(session_id) => {
                        // Dropping the handle kills the adb child; the session's
                        // forwarder task observes the closed channel and emits
                        // `LogcatClosed` for the UI.
                        logcats.remove(&session_id);
                    }
                    BackendCommand::CaptureLayout { request_id, target } => {
                        capture_layout(
                            transport.clone(),
                            &registry,
                            request_id,
                            target,
                            events.clone(),
                            context.clone(),
                        )
                        .await;
                    }
                    BackendCommand::InstallApk {
                        request_id,
                        target,
                        apk_path,
                    } => {
                        install_apk(
                            transport.clone(),
                            &registry,
                            request_id,
                            target,
                            apk_path,
                            events.clone(),
                            context.clone(),
                        )
                        .await;
                    }
                    BackendCommand::ListWebviewSockets { request_id, target } => {
                        list_webview_sockets(
                            transport.clone(),
                            &registry,
                            Arc::clone(&webview_forwards),
                            request_id,
                            target,
                            events.clone(),
                            context.clone(),
                        )
                        .await;
                    }
                    BackendCommand::ListWebviewPages { request_id, target, socket, port } => {
                        list_webview_pages(
                            transport.clone(),
                            &registry,
                            Arc::clone(&webview_forwards),
                            request_id,
                            target,
                            socket,
                            port,
                            events.clone(),
                            context.clone(),
                        )
                        .await;
                    }
                }
            }
        }
    }
}

async fn open_shell(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    shells: &mut HashMap<ShellSessionId, ActiveShell>,
    target: DeviceTarget,
    session_id: ShellSessionId,
    size: ShellSize,
    shell_event_context: ShellEventContext,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            &shell_event_context.events,
            &shell_event_context.context,
            BackendEvent::ShellFailed {
                session_id,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    target.serial.redacted(),
                ),
            },
        )
        .await;
        return;
    }
    match transport.start_shell(&target.serial, size).await {
        Ok(mut handle) => {
            let input = handle.input();
            insert_shell_input(&shell_event_context.inputs, session_id, input);
            let mut output = std::mem::replace(handle.output_mut(), mpsc::channel(1).1);
            let output_events = shell_event_context.events.clone();
            let output_context = shell_event_context.context.clone();
            let output_shell_inputs = Arc::clone(&shell_event_context.inputs);
            tokio::spawn(async move {
                while let Some(chunk) = output.recv().await {
                    let bytes = collect_shell_output_batch(chunk.bytes, &mut output).await;
                    send_event(
                        &output_events,
                        &output_context,
                        BackendEvent::ShellOutput { session_id, bytes },
                    )
                    .await;
                }
                remove_shell_input(&output_shell_inputs, session_id);
                send_event(
                    &output_events,
                    &output_context,
                    BackendEvent::ShellClosed {
                        session_id,
                        exit_code: None,
                    },
                )
                .await;
            });
            shells.insert(session_id, ActiveShell { handle });
            send_event(
                &shell_event_context.events,
                &shell_event_context.context,
                BackendEvent::ShellOpened { target, session_id },
            )
            .await;
        }
        Err(error) => {
            send_event(
                &shell_event_context.events,
                &shell_event_context.context,
                BackendEvent::ShellFailed { session_id, error },
            )
            .await;
        }
    }
}

fn insert_shell_input(
    shell_inputs: &RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>,
    session_id: ShellSessionId,
    input: mpsc::Sender<Vec<u8>>,
) {
    if let Ok(mut inputs) = shell_inputs.write() {
        inputs.insert(session_id, input);
    }
}

fn remove_shell_input(
    shell_inputs: &RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>,
    session_id: ShellSessionId,
) {
    if let Ok(mut inputs) = shell_inputs.write() {
        inputs.remove(&session_id);
    }
}

async fn collect_shell_output_batch(
    first: Vec<u8>,
    output: &mut mpsc::Receiver<fadb_adb::ShellOutputChunk>,
) -> Vec<u8> {
    let mut bytes = first;
    let deadline = tokio::time::Instant::now() + SHELL_OUTPUT_COALESCE_WINDOW;
    for _ in 1..MAX_SHELL_OUTPUT_BATCH_CHUNKS {
        match tokio::time::timeout_at(deadline, output.recv()).await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk.bytes),
            Ok(None) | Err(_) => break,
        }
    }
    bytes
}

async fn start_logcat_session(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    logcats: &mut HashMap<LogcatSessionId, ShellSessionHandle>,
    target: DeviceTarget,
    session_id: LogcatSessionId,
    shell_event_context: ShellEventContext,
) {
    if registry.current_online(&target).is_none() {
        let error = stale_target_error(&target);
        send_event(
            &shell_event_context.events,
            &shell_event_context.context,
            BackendEvent::LogcatFailed { session_id, error },
        )
        .await;
        return;
    }
    match transport.start_logcat(&target.serial).await {
        Ok(mut handle) => {
            let mut output = std::mem::replace(handle.output_mut(), mpsc::channel(1).1);
            let events = shell_event_context.events.clone();
            let context = shell_event_context.context.clone();
            tokio::spawn(async move {
                while let Some(chunk) = output.recv().await {
                    let bytes = collect_shell_output_batch(chunk.bytes, &mut output).await;
                    send_event(
                        &events,
                        &context,
                        BackendEvent::LogcatOutput { session_id, bytes },
                    )
                    .await;
                }
                send_event(&events, &context, BackendEvent::LogcatClosed { session_id }).await;
            });
            logcats.insert(session_id, handle);
            send_event(
                &shell_event_context.events,
                &shell_event_context.context,
                BackendEvent::LogcatStarted { target, session_id },
            )
            .await;
        }
        Err(error) => {
            send_event(
                &shell_event_context.events,
                &shell_event_context.context,
                BackendEvent::LogcatFailed { session_id, error },
            )
            .await;
        }
    }
}

async fn capture_layout(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    request_id: OperationId,
    target: DeviceTarget,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    let Some(record) = registry.current_online(&target) else {
        let error = stale_target_error(&target);
        send_event(
            &events,
            &context,
            BackendEvent::LayoutFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    };
    let current = record.target();
    send_event(
        &events,
        &context,
        BackendEvent::LayoutLoading {
            request_id,
            target: current.clone(),
        },
    )
    .await;
    // Spawned: a retried `uiautomator dump` can take tens of seconds on busy
    // screens and must not stall the control loop.
    tokio::spawn(async move {
        let event = match transport.dump_layout(&current.serial).await {
            Ok(mut snapshot) => {
                snapshot.target = current.clone();
                BackendEvent::LayoutCaptured {
                    request_id,
                    snapshot,
                }
            }
            Err(error) => BackendEvent::LayoutFailed {
                request_id,
                target: current,
                error,
            },
        };
        send_event(&events, &context, event).await;
    });
}

async fn install_apk(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    request_id: OperationId,
    target: DeviceTarget,
    apk_path: std::path::PathBuf,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    let Some(record) = registry.current_online(&target) else {
        let error = stale_target_error(&target);
        send_event(
            &events,
            &context,
            BackendEvent::ApkInstallFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    };
    let current = record.target();
    send_event(
        &events,
        &context,
        BackendEvent::ApkInstallLoading {
            request_id,
            target: current.clone(),
        },
    )
    .await;
    // Spawned: a streamed install can run for minutes and must not stall the
    // control loop.
    tokio::spawn(async move {
        let event = match transport.install_apk(&current.serial, &apk_path).await {
            Ok(()) => BackendEvent::ApkInstallFinished {
                request_id,
                target: current,
            },
            Err(error) => BackendEvent::ApkInstallFailed {
                request_id,
                target: current,
                error,
            },
        };
        send_event(&events, &context, event).await;
    });
}

/// Pairs with a wireless-debugging device; the success event only confirms
/// the pairing, connecting still goes through the regular connect flow.
async fn pair_device(
    transport: &dyn AdbTransport,
    request_id: OperationId,
    host: String,
    port: u16,
    code: String,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let event = match transport.pair_device(&host, port, &code).await {
        Ok(()) => BackendEvent::PairFinished { request_id },
        Err(error) => BackendEvent::PairFailed { request_id, error },
    };
    send_event(events, context, event).await;
}

async fn enable_tcpip(
    transport: &dyn AdbTransport,
    request_id: OperationId,
    serial: DeviceSerial,
    port: u16,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let event = match transport.enable_tcpip(&serial, port).await {
        Ok(()) => BackendEvent::TcpIpEnabled { request_id, serial },
        Err(error) => BackendEvent::TcpIpFailed {
            request_id,
            serial,
            error,
        },
    };
    send_event(events, context, event).await;
}

async fn list_mdns_services(
    transport: &dyn AdbTransport,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let event = match transport.mdns_services().await {
        Ok(services) => BackendEvent::MdnsServicesLoaded { services },
        Err(error) => BackendEvent::MdnsFailed { error },
    };
    send_event(events, context, event).await;
}

/// Starts the single mirror session; a running session is stopped first so
/// there is never more than one active mirror.
#[allow(clippy::too_many_arguments)]
async fn start_mirror(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    mirror: &mut Option<ActiveMirror>,
    mirror_frames: Arc<std::sync::Mutex<MirrorFrameBuffer>>,
    request_id: OperationId,
    target: DeviceTarget,
    max_size: Option<u32>,
    video_bit_rate: u32,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    stop_mirror(mirror);
    if registry.current_online(&target).is_none() {
        let error = stale_target_error(&target);
        send_event(
            events,
            context,
            BackendEvent::MirrorFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    }
    let plan = ScrcpySessionPlan {
        device: target.serial.clone(),
        max_size,
        video_bit_rate,
    };
    // 31-bit session id per the scrcpy protocol docs; derived from a v4 UUID
    // so concurrent Fadb instances pick distinct socket names.
    let scid = (uuid::Uuid::new_v4().as_u128() & 0x7fff_ffff) as u32;
    // Bare abstract name: the transport's forward_port adds the
    // `localabstract:` prefix itself.
    let socket = scrcpy_server::abstract_socket_name(scid);
    let args = scrcpy_server::server_arguments(scid, &plan);
    let cancellation = CancellationToken::new();
    let recording = Arc::new(std::sync::Mutex::new(None));
    *mirror = Some(ActiveMirror {
        cancellation: cancellation.clone(),
        recording: Arc::clone(&recording),
    });
    tokio::spawn(run_mirror_session(
        transport,
        target,
        request_id,
        args,
        socket,
        cancellation,
        recording,
        mirror_frames,
        events.clone(),
        context.clone(),
    ));
}

fn stop_mirror(mirror: &mut Option<ActiveMirror>) {
    if let Some(active) = mirror.take() {
        // The session task observes the cancellation, tears the server down,
        // and reports MirrorStopped; nothing to await here.
        active.cancellation.cancel();
    }
}

/// Records the running mirror session to `./recordings/fadb-<ts>.mp4`
/// (same convention as the screenshot panel). The session picks the request
/// up between packets and announces the file only when recording stops.
async fn start_mirror_recording(
    mirror: Option<&ActiveMirror>,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let Some(active) = mirror else {
        send_event(
            events,
            context,
            BackendEvent::OperationFailed(BridgeError::new(
                ErrorCode::Internal,
                "mirror.record_not_running",
                String::new(),
            )),
        )
        .await;
        return;
    };
    let directory = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("recordings");
    let _ = std::fs::create_dir_all(&directory);
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = directory.join(format!("fadb-{timestamp}.mp4"));
    if let Ok(mut wanted) = active.recording.lock() {
        *wanted = Some(path);
    }
}

/// Maps a finalized recording to the panel events. The demux packet loop
/// calls this from a sync closure where awaiting is impossible, so it uses
/// `try_send` — the app loop drains the channel continuously.
fn report_recording(
    outcome: scrcpy_recorder::RecorderOutcome,
    target: &DeviceTarget,
    path: &std::path::Path,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let event = match outcome {
        scrcpy_recorder::RecorderOutcome::Written(frames) => BackendEvent::MirrorRecordingSaved {
            target: target.clone(),
            path: path.to_path_buf(),
            frames,
        },
        scrcpy_recorder::RecorderOutcome::Empty => BackendEvent::MirrorRecordingFailed {
            target: target.clone(),
            error: BridgeError::new(ErrorCode::Internal, "mirror.record_empty", String::new()),
        },
        scrcpy_recorder::RecorderOutcome::Failed(detail) => BackendEvent::MirrorRecordingFailed {
            target: target.clone(),
            error: BridgeError::new(ErrorCode::Internal, "mirror.record_write_failed", detail),
        },
    };
    let _ = events.try_send(event);
    context.request_repaint();
}

/// Runs one mirror session end to end: push the pinned server jar, forward a
/// local port to the server's abstract socket, launch it inside a shell
/// session, then demux and decode the video stream until stopped or ended.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn run_mirror_session(
    transport: Arc<dyn AdbTransport>,
    target: DeviceTarget,
    request_id: OperationId,
    args: Vec<String>,
    socket: String,
    cancellation: CancellationToken,
    recording: Arc<std::sync::Mutex<Option<PathBuf>>>,
    mirror_frames: Arc<std::sync::Mutex<MirrorFrameBuffer>>,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    let serial = target.serial.clone();
    let fail =
        |key: &'static str, detail: String| BridgeError::new(ErrorCode::Internal, key, detail);
    // Tail of the server shell output, kept for surfacing startup failures.
    let server_log: Arc<std::sync::Mutex<String>> = Arc::default();
    let mut forwarded_port: Option<u16> = None;

    // Early cancellation (user hit stop while the start was still queuing)
    // skips the whole launch sequence.
    if cancellation.is_cancelled() {
        send_event(
            &events,
            &context,
            BackendEvent::MirrorStopped { request_id, target },
        )
        .await;
        return;
    }

    let temp_jar = std::env::temp_dir().join("fadb-scrcpy-server.jar");
    let startup = async {
        tokio::fs::write(&temp_jar, scrcpy_server::SERVER_JAR)
            .await
            .map_err(|error| fail("mirror.jar_write_failed", error.to_string()))?;
        let remote = RemotePath::new(scrcpy_server::SERVER_REMOTE_PATH)
            .map_err(|error| fail("mirror.jar_write_failed", error.to_string()))?;
        transport
            .push_file(
                &serial,
                &temp_jar,
                &remote,
                OverwritePolicy::ReplaceConfirmed,
                cancellation.clone(),
            )
            .await
            .map_err(|error| fail("mirror.push_failed", error.detail.clone()))?;
        // Forward tunnel: pick a free local port and release it again, so
        // adb's forward listener can bind it (same probe trick as scrcpy).
        let probe = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|error| fail("mirror.listen_failed", error.to_string()))?;
        let port = probe
            .local_addr()
            .map_err(|error| fail("mirror.listen_failed", error.to_string()))?
            .port();
        drop(probe);
        transport
            .forward_port(&serial, port, &socket)
            .await
            .map_err(|error| fail("mirror.forward_failed", error.detail.clone()))?;
        forwarded_port = Some(port);
        let mut shell = transport
            .start_shell(
                &serial,
                ShellSize::new(200, 40)
                    .map_err(|error| fail("mirror.shell_failed", error.detail.clone()))?,
            )
            .await
            .map_err(|error| fail("mirror.shell_failed", error.detail.clone()))?;
        let command = format!(
            "CLASSPATH={} app_process / com.genymobile.scrcpy.Server {}\n",
            scrcpy_server::SERVER_REMOTE_PATH,
            args.join(" ")
        );
        shell
            .input()
            .send(command.into_bytes())
            .await
            .map_err(|error| fail("mirror.shell_failed", error.to_string()))?;
        let log_writer = Arc::clone(&server_log);
        let mut output = std::mem::replace(shell.output_mut(), mpsc::channel(1).1);
        tokio::spawn(async move {
            while let Some(chunk) = output.recv().await {
                if let Ok(mut tail) = log_writer.lock() {
                    tail.push_str(&String::from_utf8_lossy(&chunk.bytes));
                    let length = tail.len();
                    if length > MIRROR_SERVER_LOG_TAIL {
                        tail.drain(..length - MIRROR_SERVER_LOG_TAIL);
                    }
                }
            }
        });
        // The server listens on the device; adb accepts our local connection
        // even before the server is up (then closes it on a failed
        // device-side connect), so poll until the stream header arrives.
        let deadline = tokio::time::Instant::now() + MIRROR_SERVER_TIMEOUT;
        let (tcp, header) = loop {
            if cancellation.is_cancelled() {
                return Err(fail("mirror.stream_failed", "cancelled".to_owned()));
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(fail("mirror.server_start_timeout", String::new()));
            }
            let Ok(Ok(mut tcp)) = tokio::time::timeout(
                MIRROR_CONNECT_ATTEMPT,
                tokio::net::TcpStream::connect(("127.0.0.1", port)),
            )
            .await
            else {
                retry_pause(&cancellation).await;
                continue;
            };
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, scrcpy_session::read_stream_header(&mut tcp))
                .await
            {
                Ok(Ok(header)) => break (tcp, header),
                // The server is not listening yet; adb closed the tunnel.
                Ok(Err(SessionError::Io(error)))
                    if error.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    retry_pause(&cancellation).await;
                }
                Ok(Err(error)) => return Err(mirror_stream_error(error)),
                Err(_) => return Err(fail("mirror.server_start_timeout", String::new())),
            }
        };
        Ok::<_, BridgeError>((
            tcp,
            shell,
            port,
            header.metadata.width,
            header.metadata.height,
        ))
    }
    .await;
    let (mut tcp, shell, port, width, height) = match startup {
        Ok(parts) => parts,
        Err(mut error) => {
            if let Ok(tail) = server_log.lock() {
                let trimmed = tail.trim();
                if !trimmed.is_empty() {
                    error.detail.push_str(" | server: ");
                    let end = trimmed.len().min(600);
                    error.detail.push_str(trimmed.get(..end).unwrap_or(trimmed));
                }
            }
            if let Some(port) = forwarded_port.take() {
                spawn_remove_forward(&transport, &serial, port);
            }
            send_event(
                &events,
                &context,
                BackendEvent::MirrorFailed {
                    request_id,
                    target,
                    error,
                },
            )
            .await;
            return;
        }
    };
    send_event(
        &events,
        &context,
        BackendEvent::MirrorStarted {
            request_id,
            target: target.clone(),
            width,
            height,
        },
    )
    .await;

    let frame_buffer = Arc::clone(&mirror_frames);
    let mut decoder = match VideoDecoder::new() {
        Ok(decoder) => decoder,
        Err(error) => {
            send_event(
                &events,
                &context,
                BackendEvent::MirrorFailed {
                    request_id,
                    target,
                    error: fail("mirror.stream_failed", error.to_string()),
                },
            )
            .await;
            return;
        }
    };
    // The recorder is owned by the packet loop; the flag is flipped by the
    // command handlers. A stop takes effect on the next packet, so latency is
    // bounded by one frame period.
    let mut recorder: Option<scrcpy_recorder::VideoRecorder> = None;
    let result = scrcpy_session::demux_packets(
        &mut tcp,
        &mut decoder,
        &cancellation,
        &mut |header, payload, frame| {
            if let Some(frame) = frame
                && let Ok(mut buffer) = frame_buffer.lock()
            {
                buffer.decoded += 1;
                buffer.frame = Some(Arc::new(frame));
            }
            let wanted = recording.lock().ok().and_then(|flag| flag.clone());
            match wanted {
                Some(path) if recorder.is_none() => {
                    recorder = Some(scrcpy_recorder::VideoRecorder::new(path, width, height));
                }
                None => {
                    if let Some(mut active) = recorder.take() {
                        let path = active.path().to_path_buf();
                        report_recording(active.finish(), &target, &path, &events, &context);
                    }
                }
                _ => {}
            }
            if let Some(active) = recorder.as_mut() {
                active.feed(header.config, header.key_frame, header.pts, payload);
            }
        },
    )
    .await;

    drop(tcp);
    let _ = shell.close().await;
    spawn_remove_forward(&transport, &serial, port);
    // A still-active recording is finalized even when the session ends first.
    if let Some(mut active) = recorder.take() {
        let path = active.path().to_path_buf();
        report_recording(active.finish(), &target, &path, &events, &context);
    }

    let event = match result {
        Ok(_) | Err(SessionError::Cancelled) => BackendEvent::MirrorStopped { request_id, target },
        Err(error) => BackendEvent::MirrorFailed {
            request_id,
            target,
            error: mirror_stream_error(error),
        },
    };
    send_event(&events, &context, event).await;
}

fn spawn_remove_forward(transport: &Arc<dyn AdbTransport>, serial: &DeviceSerial, port: u16) {
    let transport = Arc::clone(transport);
    let serial = serial.clone();
    tokio::spawn(async move {
        let _ = transport.remove_forward(&serial, port).await;
    });
}

/// Cancellable pause between forward-tunnel connect attempts.
async fn retry_pause(cancellation: &CancellationToken) {
    tokio::select! {
        () = cancellation.cancelled() => {}
        () = tokio::time::sleep(MIRROR_CONNECT_RETRY) => {}
    }
}

/// Maps stream errors to user-visible error keys.
fn mirror_stream_error(error: SessionError) -> BridgeError {
    match error {
        SessionError::Codec { id } => BridgeError::new(
            ErrorCode::Internal,
            "mirror.codec_mismatch",
            format!("codec id 0x{id:08x}"),
        ),
        other => BridgeError::new(
            ErrorCode::Internal,
            "mirror.stream_failed",
            other.to_string(),
        ),
    }
}

async fn list_webview_sockets(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    forwards: Arc<std::sync::Mutex<Vec<u16>>>,
    request_id: OperationId,
    target: DeviceTarget,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    if registry.current_online(&target).is_none() {
        let error = stale_target_error(&target);
        send_event(
            &events,
            &context,
            BackendEvent::WebviewFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    }
    send_event(
        &events,
        &context,
        BackendEvent::WebviewSocketsLoading {
            request_id,
            target: target.clone(),
        },
    )
    .await;
    let stale = forwards
        .lock()
        .map(|mut ports| std::mem::take(&mut *ports))
        .unwrap_or_default();
    for port in stale {
        let cleanup_transport = Arc::clone(&transport);
        let cleanup_target = target.clone();
        tokio::spawn(async move {
            let _ = cleanup_transport
                .remove_forward(&cleanup_target.serial, port)
                .await;
        });
    }
    match transport.list_webview_sockets(&target.serial).await {
        Ok(sockets) => {
            send_event(
                &events,
                &context,
                BackendEvent::WebviewSocketsLoaded {
                    request_id,
                    target,
                    sockets,
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                &events,
                &context,
                BackendEvent::WebviewFailed {
                    request_id,
                    target,
                    error,
                },
            )
            .await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn list_webview_pages(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    forwards: Arc<std::sync::Mutex<Vec<u16>>>,
    request_id: OperationId,
    target: DeviceTarget,
    socket: String,
    port: u16,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    if registry.current_online(&target).is_none() {
        let error = stale_target_error(&target);
        send_event(
            &events,
            &context,
            BackendEvent::WebviewFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    }
    send_event(
        &events,
        &context,
        BackendEvent::WebviewPagesLoading {
            request_id,
            target: target.clone(),
            socket: socket.clone(),
        },
    )
    .await;
    tokio::spawn(async move {
        if let Err(error) = transport.forward_port(&target.serial, port, &socket).await {
            send_event(
                &events,
                &context,
                BackendEvent::WebviewFailed {
                    request_id,
                    target,
                    error,
                },
            )
            .await;
            return;
        }
        match fetch_devtools_pages(port).await {
            Ok(pages) => {
                if let Ok(mut tracked) = forwards.lock()
                    && !tracked.contains(&port)
                {
                    tracked.push(port);
                }
                send_event(
                    &events,
                    &context,
                    BackendEvent::WebviewPagesLoaded {
                        request_id,
                        target,
                        socket,
                        port,
                        pages,
                    },
                )
                .await;
            }
            Err(error) => {
                // The forward is useless without a working DevTools endpoint;
                // drop it so the next attempt starts clean.
                let _ = transport.remove_forward(&target.serial, port).await;
                send_event(
                    &events,
                    &context,
                    BackendEvent::WebviewFailed {
                        request_id,
                        target,
                        error,
                    },
                )
                .await;
            }
        }
    });
}

/// Fetches the DevTools HTTP page list through the forwarded local port.
/// The forward stays installed so the returned debugger WebSocket URLs keep
/// working for the UI's "open DevTools" action.
async fn fetch_devtools_pages(port: u16) -> Result<Vec<WebViewPage>, BridgeError> {
    #[derive(serde::Deserialize)]
    struct DevtoolsPage {
        #[serde(default)]
        title: String,
        #[serde(default)]
        url: String,
        #[serde(default, rename = "type")]
        kind: String,
        #[serde(default, rename = "webSocketDebuggerUrl")]
        debugger_url: String,
    }

    let url = format!("http://127.0.0.1:{port}/json/list");
    let client = reqwest::Client::builder()
        .timeout(DEVTOOLS_HTTP_TIMEOUT)
        .build()
        .map_err(|error| {
            BridgeError::new(
                ErrorCode::Internal,
                "webview.pages_unreachable",
                error.to_string(),
            )
        })?;
    let response = client
        .get(&url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| {
            BridgeError::new(
                ErrorCode::AdbFailed,
                "webview.pages_unreachable",
                error.to_string(),
            )
        })?;
    let payload: Vec<DevtoolsPage> =
        response
            .json::<Vec<DevtoolsPage>>()
            .await
            .map_err(|error| {
                BridgeError::new(
                    ErrorCode::Internal,
                    "webview.pages_unreachable",
                    error.to_string(),
                )
            })?;
    Ok(payload
        .into_iter()
        .map(|page| WebViewPage {
            title: page.title,
            url: page.url,
            kind: page.kind,
            debugger_url: page.debugger_url,
        })
        .collect())
}

fn stale_target_error(target: &DeviceTarget) -> BridgeError {
    BridgeError::new(
        ErrorCode::DeviceUnavailable,
        "device.target_stale",
        target.serial.redacted(),
    )
}

async fn capture_screenshot(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    request_id: fadb_domain::OperationId,
    target: DeviceTarget,
    format: ScreenshotFormat,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            &events,
            &context,
            BackendEvent::ScreenshotFailed {
                request_id,
                target,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    send_event(
        &events,
        &context,
        BackendEvent::ScreenshotLoading {
            request_id,
            target: target.clone(),
            format,
        },
    )
    .await;
    match transport.capture_screenshot(&target.serial).await {
        Ok(png) => {
            let raw_png = png.clone();
            let decoded = tokio::task::spawn_blocking(move || decode_screenshot(&png)).await;
            let data = match decoded {
                Ok(Ok(image)) => Ok(ScreenshotData::DecodedWithPng {
                    image,
                    png: RawScreenshotPng::new(raw_png),
                }),
                Ok(Err(error)) => Err(error),
                Err(error) => Err(BridgeError::new(
                    ErrorCode::Internal,
                    "screenshot.decode_task_failed",
                    error.to_string(),
                )),
            };
            match data {
                Ok(data) => {
                    send_event(
                        &events,
                        &context,
                        BackendEvent::ScreenshotCaptured {
                            request_id,
                            target,
                            data,
                        },
                    )
                    .await;
                }
                Err(error) => {
                    send_event(
                        &events,
                        &context,
                        BackendEvent::ScreenshotFailed {
                            request_id,
                            target,
                            error,
                        },
                    )
                    .await;
                }
            }
        }
        Err(error) => {
            send_event(
                &events,
                &context,
                BackendEvent::ScreenshotFailed {
                    request_id,
                    target,
                    error,
                },
            )
            .await;
        }
    }
}

async fn list_directory(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    request_id: fadb_domain::OperationId,
    target: DeviceTarget,
    path: RemotePath,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::DirectoryFailed {
                request_id,
                target,
                path,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    send_event(
        events,
        context,
        BackendEvent::DirectoryLoading {
            request_id,
            target: target.clone(),
            path: path.clone(),
        },
    )
    .await;
    match transport.list_directory(&target.serial, &path).await {
        Ok(entries) => {
            send_event(
                events,
                context,
                BackendEvent::DirectoryLoaded {
                    request_id,
                    listing: fadb_domain::DirectoryListing {
                        target,
                        directory: path,
                        entries,
                    },
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                events,
                context,
                BackendEvent::DirectoryFailed {
                    request_id,
                    target,
                    path,
                    error,
                },
            )
            .await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn start_transfer(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    transfers: &mut HashMap<OperationId, ActiveTransfer>,
    results: mpsc::Sender<FileTaskResult>,
    request_id: OperationId,
    target: DeviceTarget,
    local_path: PathBuf,
    remote_path: RemotePath,
    overwrite: OverwritePolicy,
    upload: bool,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::FileTransferFailed {
                request_id,
                target,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    let direction = if upload {
        FileTransferDirection::Upload
    } else {
        FileTransferDirection::Download
    };
    let cancellation = CancellationToken::new();
    transfers.insert(
        request_id,
        ActiveTransfer {
            target: target.clone(),
            cancellation: cancellation.clone(),
        },
    );
    send_event(
        events,
        context,
        BackendEvent::FileTransferStarted {
            request_id,
            direction,
            target: target.clone(),
            remote_path: remote_path.clone(),
            local_path: local_path.clone(),
        },
    )
    .await;
    let progress_events = events.clone();
    let progress_context = context.clone();
    let progress_target = target.clone();
    let progress: TransferProgressCallback = Arc::new(move |update| {
        // Progress is advisory: never stall or fail a transfer just because the
        // UI event queue is temporarily busy.
        let _ = progress_events.try_send(BackendEvent::FileTransferProgress {
            request_id,
            target: progress_target.clone(),
            received: update.transferred,
            total: update.total,
        });
        progress_context.request_repaint();
    });
    tokio::spawn(async move {
        let transfer = if upload {
            transport
                .push_file_with_progress(
                    &target.serial,
                    &local_path,
                    &remote_path,
                    overwrite,
                    cancellation,
                    Some(Arc::clone(&progress)),
                )
                .await
        } else {
            transport
                .pull_file_with_progress(
                    &target.serial,
                    &remote_path,
                    &local_path,
                    overwrite,
                    cancellation,
                    Some(progress),
                )
                .await
        };
        let result = transfer.map(|()| FileTransferSummary {
            direction,
            target: target.clone(),
            remote_path,
            local_path,
        });
        let _ = results
            .send(FileTaskResult::Transfer {
                request_id,
                target,
                result,
            })
            .await;
    });
}

fn cancel_stale_transfers(
    registry: &DeviceRegistry,
    transfers: &HashMap<OperationId, ActiveTransfer>,
) {
    for active in transfers.values() {
        if registry.current_online(&active.target).is_none() {
            active.cancellation.cancel();
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn start_mutation(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    results: mpsc::Sender<FileTaskResult>,
    request_id: OperationId,
    target: DeviceTarget,
    kind: RemoteFileMutationKind,
    path: RemotePath,
    destination: Option<RemotePath>,
    confirmed: bool,
) {
    let unavailable = registry.current_online(&target).is_none();
    let invalid_delete = kind == RemoteFileMutationKind::DeleteFile && !confirmed;
    let result = if unavailable {
        Err(BridgeError::new(
            ErrorCode::DeviceUnavailable,
            "device.target_stale",
            "device is no longer online",
        ))
    } else if invalid_delete {
        Err(BridgeError::invalid_input(
            "file.delete_confirmation_required",
        ))
    } else {
        Ok(())
    };
    if let Err(error) = result {
        let _ = results
            .send(FileTaskResult::Mutation {
                request_id,
                target: target.clone(),
                result: Err(error),
            })
            .await;
        return;
    }
    tokio::spawn(async move {
        let operation = match kind {
            RemoteFileMutationKind::CreateDirectory => {
                transport.create_directory(&target.serial, &path).await
            }
            RemoteFileMutationKind::Rename => match destination.as_ref() {
                Some(destination) => {
                    transport
                        .rename_entry(&target.serial, &path, destination)
                        .await
                }
                None => Err(BridgeError::invalid_input(
                    "file.rename_destination_missing",
                )),
            },
            RemoteFileMutationKind::DeleteFile => {
                transport.delete_file(&target.serial, &path).await
            }
        };
        let result = operation.map(|()| RemoteFileMutationSummary {
            kind,
            target: target.clone(),
            path,
            destination,
        });
        let _ = results
            .send(FileTaskResult::Mutation {
                request_id,
                target,
                result,
            })
            .await;
    });
}

async fn finish_file_task(
    task: FileTaskResult,
    transfers: &mut HashMap<OperationId, ActiveTransfer>,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let event = match task {
        FileTaskResult::Transfer {
            request_id,
            target,
            result,
        } => {
            transfers.remove(&request_id);
            match result {
                Ok(summary) => BackendEvent::FileTransferCompleted {
                    request_id,
                    summary,
                },
                Err(error) if error.code == ErrorCode::Cancelled => {
                    BackendEvent::FileTransferCancelled { request_id, target }
                }
                Err(error) => BackendEvent::FileTransferFailed {
                    request_id,
                    target,
                    error,
                },
            }
        }
        FileTaskResult::Mutation {
            request_id,
            target,
            result,
        } => match result {
            Ok(summary) => BackendEvent::FileMutationCompleted {
                request_id,
                summary,
            },
            Err(error) => BackendEvent::FileMutationFailed {
                request_id,
                target,
                error,
            },
        },
    };
    send_event(events, context, event).await;
}

fn decode_screenshot(png: &[u8]) -> Result<ScreenshotImage, BridgeError> {
    let image = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png)
        .decode()
        .map_err(|error| {
            BridgeError::new(
                ErrorCode::InvalidInput,
                "screenshot.decode_failed",
                error.to_string(),
            )
        })?;
    let width = image.width();
    let height = image.height();
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if width > MAX_SCREENSHOT_DIMENSION
        || height > MAX_SCREENSHOT_DIMENSION
        || pixels > MAX_SCREENSHOT_PIXELS
    {
        return Err(BridgeError::new(
            ErrorCode::OutputLimit,
            "screenshot.dimensions_too_large",
            format!("{width}x{height}"),
        ));
    }
    ScreenshotImage::new(width, height, image.to_rgba8().into_raw())
}

async fn initialize_transport(
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) -> Arc<dyn AdbTransport> {
    if fake_backend_enabled() {
        let transport: Arc<dyn AdbTransport> = Arc::new(FakeAdbTransport::default());
        send_event(
            events,
            context,
            BackendEvent::AdbReady {
                path: "fake://adb".to_owned(),
                version: transport
                    .version()
                    .await
                    .unwrap_or_else(|_| "fake".to_owned()),
            },
        )
        .await;
        return transport;
    }

    let explicit = std::env::var_os("FADB_ADB").map(PathBuf::from);
    // An explicit FADB_ADB is a directive, not a hint: when it points at a
    // missing file, surface that instead of silently falling back to the
    // SDK/PATH search, which would mask the misconfiguration.
    if let Some(path) = explicit.as_ref()
        && !path.is_file()
    {
        let error = BridgeError::new(
            ErrorCode::AdbNotFound,
            "adb.fadb_adb_invalid",
            path.display().to_string(),
        );
        warn!(
            fadb_adb = %path.display(),
            "FADB_ADB points to a missing executable; using fake backend"
        );
        send_event(events, context, BackendEvent::AdbUnavailable(error)).await;
        return Arc::new(FakeAdbTransport::default());
    }
    match AdbLocator::new(explicit).locate() {
        Ok(path) => {
            let transport: Arc<dyn AdbTransport> = Arc::new(ProcessAdbTransport::new(path.clone()));
            match transport.version().await {
                Ok(version) => {
                    info!(adb = %path.display(), "ADB initialized");
                    send_event(
                        events,
                        context,
                        BackendEvent::AdbReady {
                            path: path.display().to_string(),
                            version,
                        },
                    )
                    .await;
                    transport
                }
                Err(error) => {
                    warn!(detail = %error.detail, "ADB version check failed; using fake backend");
                    send_event(events, context, BackendEvent::AdbUnavailable(error)).await;
                    Arc::new(FakeAdbTransport::default())
                }
            }
        }
        Err(error) => {
            warn!(detail = %error.detail, "ADB not found; using fake backend");
            send_event(events, context, BackendEvent::AdbUnavailable(error)).await;
            Arc::new(FakeAdbTransport::default())
        }
    }
}

/// Resolve the AI provider for this session.
///
/// A placeholder [`FakeAiProvider`] is advertised in fake mode; otherwise the
/// session starts unconfigured and the UI installs a real provider with
/// [`BackendCommand::ConfigureAi`], which reports `AiReady`/`AiUnavailable`.
async fn initialize_ai(
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) -> Option<Arc<dyn fadb_ai::AiProvider>> {
    if fake_backend_enabled() {
        let provider: Arc<dyn fadb_ai::AiProvider> = Arc::new(fadb_ai::FakeAiProvider::new());
        send_event(
            events,
            context,
            BackendEvent::AiReady {
                kind: provider.kind().to_owned(),
                model: provider.model().to_owned(),
            },
        )
        .await;
        return Some(provider);
    }

    send_event(
        events,
        context,
        BackendEvent::AiUnavailable {
            reason: "no provider configured".to_owned(),
        },
    )
    .await;
    None
}

/// Install or remove the session's AI provider in response to
/// [`BackendCommand::ConfigureAi`].
///
/// The API key travels only through the command and the provider's in-memory
/// config; it is never logged and never included in error details.
async fn configure_ai(
    provider_slot: &mut Option<Arc<dyn fadb_ai::AiProvider>>,
    settings: Option<fadb_domain::AiSettings>,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let Some(settings) = settings else {
        *provider_slot = None;
        send_event(
            events,
            context,
            BackendEvent::AiUnavailable {
                reason: "disabled by user".to_owned(),
            },
        )
        .await;
        return;
    };
    let config = fadb_ai::AiProviderConfig {
        kind: fadb_ai::OPENAI_COMPATIBLE_KIND.to_owned(),
        endpoint: settings.endpoint,
        model: settings.model,
        auth: fadb_ai::AuthTokenSource::Inline {
            value: settings.api_key,
        },
        timeout_seconds: settings.timeout_seconds,
    };
    match fadb_ai::OpenAiCompatibleProvider::new(config) {
        Ok(provider) => {
            let kind = fadb_ai::AiProvider::kind(&provider).to_owned();
            let model = fadb_ai::AiProvider::model(&provider).to_owned();
            info!(kind = %kind, model = %model, "AI provider configured");
            *provider_slot = Some(Arc::new(provider));
            send_event(events, context, BackendEvent::AiReady { kind, model }).await;
        }
        Err(error) => {
            *provider_slot = None;
            warn!(reason = %error, "AI configuration rejected");
            send_event(
                events,
                context,
                BackendEvent::AiUnavailable {
                    reason: error.to_string(),
                },
            )
            .await;
        }
    }
}

async fn run_ai_chat(
    provider: Option<Arc<dyn fadb_ai::AiProvider>>,
    request_id: fadb_domain::OperationId,
    prompt: String,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    let Some(provider) = provider else {
        send_event(
            &events,
            &context,
            BackendEvent::AiChatFailed {
                request_id,
                error: BridgeError::new(
                    ErrorCode::Internal,
                    "ai.not_configured",
                    "no AI provider is configured",
                ),
            },
        )
        .await;
        return;
    };

    let request = fadb_ai::ChatRequest::new(vec![
        fadb_ai::ChatMessage::new(fadb_ai::ChatRole::System, FADB_SYSTEM_PROMPT),
        fadb_ai::ChatMessage::user(prompt),
    ])
    .authorized_by(
        fadb_ai::ContextAuthorization::none().grant(fadb_ai::ContextGrant::SystemPrompt),
    );

    let result = provider.complete(&request).await;
    match result {
        Ok(response) => {
            send_event(
                &events,
                &context,
                BackendEvent::AiChatCompleted {
                    request_id,
                    reply: response.message.content,
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                &events,
                &context,
                BackendEvent::AiChatFailed {
                    request_id,
                    error: BridgeError::new(
                        ErrorCode::Internal,
                        "ai.request_failed",
                        error.to_string(),
                    ),
                },
            )
            .await;
        }
    }
}

const FADB_SYSTEM_PROMPT: &str = "You are Fadb's assistant. Fadb is a pure-Rust Android debugging \
desktop app and has no command-line tool of its own. Every command you suggest must be a standard \
ADB command starting with `adb` (for example `adb shell cat /proc/meminfo`); never invent a \
`fadb` CLI. Answer in the user's language. Keep replies concise and focused on Android debugging, \
ADB, and the device the user is testing.";

async fn refresh_devices(
    transport: &Arc<dyn AdbTransport>,
    registry: &mut DeviceRegistry,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    report_errors: bool,
) -> Result<(), BridgeError> {
    // Capture the selected online target before reconciling: only a target
    // that appeared or changed generation (reconnect, offline → online) needs
    // a fresh overview. The background poll must not re-fetch it every few
    // seconds, which would keep interrupting the panels with a spinner.
    let previous_target = registry.current_online_target();
    match transport.list_devices().await {
        Ok(devices) => {
            let snapshot = registry.reconcile(devices);
            send_event(events, context, BackendEvent::DevicesChanged(snapshot)).await;
            let current_target = registry.current_online_target();
            if let Some(target) = current_target
                && Some(&target) != previous_target.as_ref()
            {
                spawn_overview_load(
                    Arc::clone(transport),
                    target,
                    events.clone(),
                    context.clone(),
                );
            }
            Ok(())
        }
        Err(error) => {
            // A manual refresh reports the failure; the poll stays silent so
            // a permanently failing adb does not paint an error every tick.
            if report_errors {
                send_event(
                    events,
                    context,
                    BackendEvent::OperationFailed(error.clone()),
                )
                .await;
            } else {
                tracing::debug!(detail = %error.detail, "background device refresh failed");
            }
            Err(error)
        }
    }
}

/// Fetches a device overview on a background task.
///
/// The backend loop stays free while the several `adb shell` calls run, so
/// switching between devices (and every other command) is not serialized
/// behind the previous device's overview. Results carry the [`DeviceTarget`]
/// they were requested for; the UI ignores or prunes stale generations.
fn spawn_overview_load(
    transport: Arc<dyn AdbTransport>,
    target: DeviceTarget,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    tokio::spawn(async move {
        send_event(
            &events,
            &context,
            BackendEvent::OverviewLoading(target.clone()),
        )
        .await;
        match transport.device_overview(&target.serial).await {
            Ok(overview) => {
                send_event(
                    &events,
                    &context,
                    BackendEvent::OverviewLoaded {
                        target,
                        overview: Box::new(overview),
                    },
                )
                .await;
            }
            Err(error) => send_event(&events, &context, BackendEvent::OperationFailed(error)).await,
        }
    });
}

async fn load_processes(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::ProcessesFailed {
                target,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "selected device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    let event_target = target.clone();
    send_event(
        events,
        context,
        BackendEvent::ProcessesLoading(target.clone()),
    )
    .await;
    match transport.list_processes(&target.serial).await {
        Ok(processes) => {
            send_event(
                events,
                context,
                BackendEvent::ProcessesLoaded(ProcessSnapshot {
                    target: event_target,
                    processes,
                }),
            )
            .await;
        }
        Err(error) => {
            send_event(
                events,
                context,
                BackendEvent::ProcessesFailed { target, error },
            )
            .await;
        }
    }
}

async fn load_performance(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::PerformanceFailed {
                target,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "selected device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    let event_target = target.clone();
    send_event(
        events,
        context,
        BackendEvent::PerformanceLoading(target.clone()),
    )
    .await;
    match transport.performance_metrics(&target.serial).await {
        Ok(metrics) => {
            send_event(
                events,
                context,
                BackendEvent::PerformanceLoaded(PerformanceSnapshot {
                    target: event_target,
                    metrics,
                }),
            )
            .await;
        }
        Err(error) => {
            send_event(
                events,
                context,
                BackendEvent::PerformanceFailed { target, error },
            )
            .await;
        }
    }
}

async fn send_event(
    sender: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    event: BackendEvent,
) {
    if sender.send(event).await.is_ok() {
        context.request_repaint();
    }
}

async fn load_applications(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::ApplicationsFailed {
                target,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "selected device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    let event_target = target.clone();
    send_event(
        events,
        context,
        BackendEvent::ApplicationsLoading(target.clone()),
    )
    .await;
    match transport.list_applications(&target.serial).await {
        Ok(applications) => {
            send_event(
                events,
                context,
                BackendEvent::ApplicationsLoaded(ApplicationSnapshot {
                    target: event_target,
                    applications,
                }),
            )
            .await;
        }
        Err(error) => {
            send_event(
                events,
                context,
                BackendEvent::ApplicationsFailed { target, error },
            )
            .await;
        }
    }
}

/// Extracts launcher labels/icons; failures are silently skipped because the
/// grid renders a package-name label and fallback tile for missing metadata.
/// Concurrent per-package requests: each extraction is a half dozen
/// adb round trips, so serial fetching made the grid trickle in. The
/// device serializes real work in adbd anyway; this only overlaps the
/// process spawns, transfers, and host-side parsing.
const METADATA_FETCH_CONCURRENCY: usize = 6;

async fn load_application_metadata(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    packages: Vec<PackageName>,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        return;
    }
    futures_util::stream::iter(packages.into_iter().map(|package| async {
        let metadata = transport
            .application_metadata(&target.serial, &package)
            .await;
        if let Ok(Some(metadata)) = metadata {
            send_event(
                events,
                context,
                BackendEvent::ApplicationMetadataLoaded {
                    target: target.clone(),
                    package,
                    metadata,
                },
            )
            .await;
        }
    }))
    .buffer_unordered(METADATA_FETCH_CONCURRENCY)
    .for_each(|()| async {})
    .await;
}

async fn load_application_details(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    request_id: OperationId,
    target: DeviceTarget,
    package: PackageName,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::ApplicationDetailsFailed {
                request_id,
                target,
                package,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "selected device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    send_event(
        events,
        context,
        BackendEvent::ApplicationDetailsLoading {
            request_id,
            target: target.clone(),
            package: package.clone(),
        },
    )
    .await;
    match transport
        .application_details(&target.serial, &package)
        .await
    {
        Ok(details) => {
            send_event(
                events,
                context,
                BackendEvent::ApplicationDetailsLoaded {
                    request_id,
                    details,
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                events,
                context,
                BackendEvent::ApplicationDetailsFailed {
                    request_id,
                    target,
                    package,
                    error,
                },
            )
            .await;
        }
    }
}

// One argument per event field; the transport is borrowed like the other
// handlers.
#[allow(clippy::too_many_arguments)]
async fn run_application_action(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    request_id: OperationId,
    action: ApplicationAction,
    target: DeviceTarget,
    package: PackageName,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    if registry.current_online(&target).is_none() {
        send_event(
            events,
            context,
            BackendEvent::ApplicationActionFailed {
                request_id,
                action,
                target,
                package,
                error: BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.target_stale",
                    "selected device is no longer online",
                ),
            },
        )
        .await;
        return;
    }
    send_event(
        events,
        context,
        BackendEvent::ApplicationActionStarted {
            request_id,
            action,
            target: target.clone(),
            package: package.clone(),
        },
    )
    .await;
    let result = perform_application_action(transport, action, &target, &package).await;
    match result {
        Ok(()) => {
            send_event(
                events,
                context,
                BackendEvent::ApplicationActionCompleted {
                    request_id,
                    action,
                    target,
                    package,
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                events,
                context,
                BackendEvent::ApplicationActionFailed {
                    request_id,
                    action,
                    target,
                    package,
                    error,
                },
            )
            .await;
        }
    }
}

/// Delivers one remote-control key press. Fire-and-forget by design: only
/// failures surface, through the generic error event.
async fn send_key_event(
    transport: &dyn AdbTransport,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    keycode: u32,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let error = if registry.current_online(&target).is_none() {
        Some(BridgeError::new(
            ErrorCode::DeviceUnavailable,
            "device.target_stale",
            "selected device is no longer online",
        ))
    } else {
        transport
            .send_key_event(&target.serial, keycode)
            .await
            .err()
    };
    if let Some(error) = error {
        send_event(events, context, BackendEvent::OperationFailed(error)).await;
    }
}

/// Dispatches one package action against the transport.
async fn perform_application_action(
    transport: &dyn AdbTransport,
    action: ApplicationAction,
    target: &DeviceTarget,
    package: &PackageName,
) -> Result<(), BridgeError> {
    match action {
        ApplicationAction::Launch => transport.launch_application(&target.serial, package).await,
        ApplicationAction::ForceStop => {
            transport
                .force_stop_application(&target.serial, package)
                .await
        }
        ApplicationAction::ClearData => {
            transport
                .clear_application_data(&target.serial, package)
                .await
        }
        ApplicationAction::Freeze => {
            transport
                .set_application_frozen(&target.serial, package, true)
                .await
        }
        ApplicationAction::Unfreeze => {
            transport
                .set_application_frozen(&target.serial, package, false)
                .await
        }
        ApplicationAction::Uninstall => {
            transport
                .uninstall_application(&target.serial, package)
                .await
        }
    }
}

fn fake_backend_enabled() -> bool {
    std::env::var("FADB_FAKE")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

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

/// Query both release APIs concurrently and pick the best update they
/// advertise.
///
/// reqwest honors the OS proxy settings (environment variables and the system
/// configuration). A failure on one host is tolerated as long as the other
/// answers; only when both fail does the UI show a [`BridgeError`]. Both
/// `/releases/latest` endpoints already skip drafts and prereleases.
async fn check_for_update() -> Result<UpdateCheckOutcome, BridgeError> {
    let failure = |error: reqwest::Error| {
        BridgeError::new(
            ErrorCode::Internal,
            "update.check_failed",
            error.to_string(),
        )
    };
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
        return Err(BridgeError::new(
            ErrorCode::Internal,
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
pub(crate) fn staged_update_path(exe: &std::path::Path) -> PathBuf {
    exe.with_extension("exe.new")
}

/// Download the binary advertised by `info` next to the running executable,
/// verify it against the release's checksum manifest, and stage it for the
/// UI-triggered swap. Progress is throttled to one event per
/// [`UPDATE_PROGRESS_INTERVAL`]; cancellation or any failure deletes the
/// partial file and is reported through `UpdateDownloadFinished`.
async fn download_update(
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
        .map_err(|error| fail("update.download_failed", error))?;
    let mut failures = Vec::new();
    let mut last_error = None;
    for (index, location) in locations.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(fail("update.cancelled", "cancelled by user"));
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
                if error.message_key == "update.cancelled" {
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
        .map_err(|error| fail("update.download_failed", error))?;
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
            return Err(fail("update.cancelled", "cancelled by user"));
        }
        let Some(chunk) = download
            .chunk()
            .await
            .map_err(|error| fail("update.download_failed", error))?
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
        .map_err(|error| fail("update.checksum_failed", error))?
        .text()
        .await
        .map_err(|error| fail("update.checksum_failed", error))?;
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
