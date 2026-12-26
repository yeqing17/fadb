use std::{
    collections::{HashMap, HashSet},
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
    AdbEndpoint, ApplicationAction, ApplicationSnapshot, BackendCommand, BackendEvent, BridgeError,
    DeviceDescriptor, DeviceSerial, DeviceTarget, ErrorCode, FileTransferDirection,
    FileTransferSummary, LogcatSessionId, OperationId, OverwritePolicy, PackageName,
    PerformanceSnapshot, ProcessSnapshot, RawScreenshotPng, RemoteFileMutationKind,
    RemoteFileMutationSummary, RemotePath, ScreenshotData, ScreenshotFormat, ScreenshotImage,
    ShellSessionId, ShellSize,
};
use fadb_test_support::FakeAdbTransport;
use futures_util::StreamExt;
use tokio::{runtime::Builder, sync::mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

mod mirror;
mod update;
mod webview;

pub use mirror::MirrorFrameBuffer;
use mirror::{ActiveMirror, start_mirror, start_mirror_recording, stop_mirror};
pub use update::staged_update_path;
use webview::{WebviewForward, list_webview_pages, list_webview_sockets};

const CHANNEL_CAPACITY: usize = 64;
const MAX_SHELL_OUTPUT_BATCH_CHUNKS: usize = 8;
const SHELL_OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(8);
const MAX_SCREENSHOT_DIMENSION: u32 = 8192;
const MAX_SCREENSHOT_PIXELS: u64 = 16_777_216;
/// Background device-list poll. Keeps the device manager and the top-bar
/// selector accurate without a manual refresh: unplugged devices and dropped
/// network endpoints disappear within one interval instead of lingering as
/// stale rows. `adb devices` is a single cheap process call.
const DEVICE_POLL_INTERVAL: Duration = Duration::from_secs(3);
/// How long the window waits on exit for the backend to release its
/// resources before the process is allowed to end anyway.
const BACKEND_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// How long shutdown waits for the mirror task to close its shell and
/// forward after its cancellation token is fired.
const MIRROR_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

struct ActiveShell {
    handle: ShellSessionHandle,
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
    shutdown: CancellationToken,
    backend_done: Option<std::sync::mpsc::Receiver<()>>,
    backend_thread: Option<thread::JoinHandle<()>>,
}

impl RuntimeBridge {
    pub fn spawn(context: egui::Context) -> Self {
        Self::start(context, None)
    }

    /// Starts the backend on an already-built transport instead of resolving
    /// ADB or the fake backend from the environment. Integration tests use
    /// this to drive the real runtime loop against [`FakeAdbTransport`] and
    /// inject faults into individual operations.
    pub fn spawn_with_transport(context: egui::Context, transport: Arc<dyn AdbTransport>) -> Self {
        Self::start(context, Some(transport))
    }

    fn start(context: egui::Context, injected: Option<Arc<dyn AdbTransport>>) -> Self {
        let (command_tx, command_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (event_tx, event_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let shell_inputs = Arc::new(RwLock::new(HashMap::new()));
        let mirror_frames = Arc::new(std::sync::Mutex::new(MirrorFrameBuffer::default()));

        let backend_context = context.clone();
        let backend_shell_inputs = Arc::clone(&shell_inputs);
        let backend_mirror_frames = Arc::clone(&mirror_frames);
        let shutdown = CancellationToken::new();
        let backend_shutdown = shutdown.clone();
        let (backend_done_tx, backend_done_rx) = std::sync::mpsc::channel::<()>();
        let backend_thread = thread::Builder::new()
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
                    injected,
                    backend_shutdown,
                ));
                let _ = backend_done_tx.send(());
            })
            .expect("backend thread must start");

        Self {
            command_tx,
            shell_inputs,
            event_rx,
            context,
            mirror_frames,
            shutdown,
            backend_done: Some(backend_done_rx),
            backend_thread: Some(backend_thread),
        }
    }

    /// Stops the backend and waits briefly for its cleanup to finish: open
    /// shells and logcat sessions are closed, transfers and a running update
    /// download are cancelled and WebView port forwards are removed. Called
    /// from the window's exit hook; a second call is a no-op.
    pub fn shutdown(&mut self) {
        self.shutdown.cancel();
        if let Some(done) = self.backend_done.take() {
            let _ = done.recv_timeout(BACKEND_SHUTDOWN_GRACE);
        }
        if self
            .backend_thread
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
            && let Some(thread) = self.backend_thread.take()
        {
            let _ = thread.join();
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

    /// Waits for the next backend event. Intended for tests that drive the
    /// runtime directly instead of going through the egui application loop.
    pub async fn next_event(&mut self) -> Option<BackendEvent> {
        self.event_rx.recv().await
    }
}

impl Drop for RuntimeBridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[allow(clippy::too_many_lines)]
async fn run_backend(
    mut commands: mpsc::Receiver<BackendCommand>,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
    shell_inputs: Arc<RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>>,
    mirror_frames: Arc<std::sync::Mutex<MirrorFrameBuffer>>,
    injected_transport: Option<Arc<dyn AdbTransport>>,
    shutdown: CancellationToken,
) {
    let transport = match injected_transport {
        Some(transport) => {
            send_event(
                &events,
                &context,
                BackendEvent::AdbReady {
                    path: "injected://transport".to_owned(),
                    version: transport
                        .version()
                        .await
                        .unwrap_or_else(|_| "injected".to_owned()),
                },
            )
            .await;
            transport
        }
        None => initialize_transport(&events, &context).await,
    };
    let mut ai_provider = initialize_ai(&events, &context).await;
    let mut registry = DeviceRegistry::default();
    // Online targets published by the last device refresh. Spawned overview
    // tasks use this to drop work and results for connections that have since
    // gone away or been replaced by a new generation.
    let (online_targets_tx, _) = tokio::sync::watch::channel(Vec::<DeviceTarget>::new());
    let mut shells = HashMap::<ShellSessionId, ActiveShell>::new();
    let mut logcats = HashMap::<LogcatSessionId, ShellSessionHandle>::new();
    let webview_forwards = Arc::new(std::sync::Mutex::new(Vec::<WebviewForward>::new()));
    let mut mirror: Option<ActiveMirror> = None;
    let mut transfers = HashMap::<OperationId, ActiveTransfer>::new();
    // At most one update download runs at a time. The slot is released when
    // the spawned task reports back, or immediately when it is cancelled, so
    // a finished or failed attempt never blocks the next `DownloadUpdate`.
    let mut update_download = update::UpdateDownloadSlot::default();
    let (update_finished_tx, mut update_finished_rx) = mpsc::unbounded_channel::<u64>();
    let shell_event_context = ShellEventContext {
        events: events.clone(),
        context: context.clone(),
        inputs: shell_inputs,
    };
    let (file_result_tx, mut file_result_rx) = mpsc::channel(CHANNEL_CAPACITY);
    // Interactive shell and logcat handshakes can block for as long as `adb`
    // takes to answer, so they run on their own tasks and report back here to
    // publish the opened session.
    let (shell_open_tx, mut shell_open_rx) = mpsc::channel::<ShellOpenResult>(CHANNEL_CAPACITY);
    let (logcat_open_tx, mut logcat_open_rx) = mpsc::channel::<LogcatOpenResult>(CHANNEL_CAPACITY);
    // Session ids whose handshake is still in flight, plus sessions closed by
    // the UI while their handshake was pending. The control loop owns both so
    // a close racing an open never leaves an orphan session behind.
    let mut pending_shells = HashSet::<ShellSessionId>::new();
    let mut closed_pending_shells = HashSet::<ShellSessionId>::new();
    let mut pending_logcats = HashSet::<LogcatSessionId>::new();
    let mut stopped_pending_logcats = HashSet::<LogcatSessionId>::new();
    // Device listings and endpoint connections can take seconds when adb is
    // slow to answer, so they run on their own tasks and report back here.
    let (device_listing_tx, mut device_listing_rx) =
        mpsc::channel::<DeviceListing>(CHANNEL_CAPACITY);
    // `adb connect` / `adb disconnect` answer on their own task, followed by
    // the device listing that publishes the new state.
    let (endpoint_outcome_tx, mut endpoint_outcome_rx) =
        mpsc::channel::<EndpointOutcome>(CHANNEL_CAPACITY);
    let mut device_listing_in_flight = false;
    let mut device_listing_pending: Option<bool> = None;
    let _ = refresh_devices(
        &transport,
        &mut registry,
        &events,
        &context,
        &online_targets_tx,
        false,
    )
    .await;
    cancel_stale_transfers(&registry, &transfers);
    // Background discovery: `interval` yields immediately on the first tick,
    // but the startup refresh above already ran, so consume it here and only
    // poll after a full interval.
    let mut device_poll = tokio::time::interval(DEVICE_POLL_INTERVAL);
    device_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    device_poll.tick().await;

    loop {
        tokio::select! {
            () = shutdown.cancelled() => break,
            result = file_result_rx.recv() => {
                if let Some(result) = result {
                    finish_file_task(result, &mut transfers, &events, &context).await;
                }
            }
            Some(finished) = update_finished_rx.recv() => {
                update_download.complete(finished);
            }
            Some(listing) = device_listing_rx.recv() => {
                device_listing_in_flight = false;
                if apply_device_listing(
                    &transport,
                    &mut registry,
                    &events,
                    &context,
                    &online_targets_tx,
                    listing.outcome,
                    listing.report_errors,
                )
                .await
                .is_ok()
                {
                    cancel_stale_transfers(&registry, &transfers);
                }
                if let Some(report_errors) = device_listing_pending.take() {
                    device_listing_in_flight = true;
                    spawn_device_listing(&transport, &device_listing_tx, report_errors);
                }
            }
            Some(outcome) = endpoint_outcome_rx.recv() => {
                let refreshed = match outcome.refresh {
                    Some(listing) => apply_device_listing(
                        &transport,
                        &mut registry,
                        &events,
                        &context,
                        &online_targets_tx,
                        listing,
                        false,
                    )
                    .await
                    .is_ok(),
                    None => false,
                };
                if refreshed {
                    cancel_stale_transfers(&registry, &transfers);
                }
                match (outcome.action, outcome.result) {
                    (EndpointAction::Disconnect, Ok(())) => {}
                    (EndpointAction::Disconnect, Err(error)) => {
                        send_event(
                            &events,
                            &context,
                            BackendEvent::OperationFailed(error),
                        )
                        .await;
                    }
                    (EndpointAction::Connect, Ok(())) => {
                        if refreshed {
                            send_event(
                                &events,
                                &context,
                                BackendEvent::AdbConnected(outcome.endpoint),
                            )
                            .await;
                        } else {
                            send_event(
                                &events,
                                &context,
                                BackendEvent::AdbConnectFailed {
                                    endpoint: outcome.endpoint,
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
                    (EndpointAction::Connect, Err(error)) => {
                        send_event(
                            &events,
                            &context,
                            BackendEvent::AdbConnectFailed {
                                endpoint: outcome.endpoint,
                                error,
                            },
                        )
                        .await;
                    }
                }
            }
            Some(opened) = shell_open_rx.recv() => {
                pending_shells.remove(&opened.session_id);
                if closed_pending_shells.remove(&opened.session_id) {
                    // The tab was closed before `adb shell` answered: dropping
                    // the handle cancels it, and no open event is announced.
                    drop(opened.result);
                } else {
                    register_opened_shell(&mut shells, &shell_event_context, opened).await;
                }
            }
            Some(opened) = logcat_open_rx.recv() => {
                pending_logcats.remove(&opened.session_id);
                if stopped_pending_logcats.remove(&opened.session_id) {
                    drop(opened.result);
                } else {
                    register_opened_logcat(&mut logcats, &shell_event_context, opened).await;
                }
            }
            _ = device_poll.tick() => {
                // Failures stay quiet: a missing adb already surfaced at
                // startup, and repeating the same error every few seconds
                // would bury the content under a permanent error card.
                // Only one listing runs at a time; if adb is still answering
                // the previous one, this tick is skipped rather than queued.
                if !device_listing_in_flight {
                    device_listing_in_flight = true;
                    spawn_device_listing(&transport, &device_listing_tx, false);
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { break };
                match command {
                    BackendCommand::RefreshDevices => {
                        // A manual refresh reports its failure, so if a
                        // background listing is already running, remember
                        // to run one more with error reporting afterwards.
                        if device_listing_in_flight {
                            device_listing_pending = Some(true);
                        } else {
                            device_listing_in_flight = true;
                            spawn_device_listing(&transport, &device_listing_tx, true);
                        }
                    }
                    // Device round-trips run on their own tasks: one slow
                    // device question must not stop the control loop from
                    // serving shell input, cancellations or device polling.
                    BackendCommand::PairDevice {
                        request_id,
                        host,
                        port,
                        code,
                    } => {
                        let transport = Arc::clone(&transport);
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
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
                        });
                    }
                    BackendCommand::EnableTcpIp {
                        request_id,
                        serial,
                        port,
                    } => {
                        let transport = Arc::clone(&transport);
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            enable_tcpip(
                                transport.as_ref(),
                                request_id,
                                serial,
                                port,
                                &events,
                                &context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::ListMdnsServices => {
                        let transport = Arc::clone(&transport);
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            list_mdns_services(transport.as_ref(), &events, &context).await;
                        });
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
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            send_key_event(
                                transport.as_ref(),
                                &registry,
                                target,
                                keycode,
                                &events,
                                &context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::CheckForUpdates => {
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            let outcome = update::check_for_update().await;
                            send_event(&events, &context, BackendEvent::UpdateChecked(outcome))
                                .await;
                        });
                    }
                    BackendCommand::DownloadUpdate(info) => {
                        // One download at a time; a request while one is
                        // already running is dropped rather than queued.
                        if let Some((attempt, token)) = update_download.begin() {
                            let events = events.clone();
                            let context = context.clone();
                            let finished = update_finished_tx.clone();
                            tokio::spawn(async move {
                                update::download_update(info, events, context, token).await;
                                // Tell the loop this attempt is over even when
                                // it was cancelled, so the slot can never stay
                                // busy after a failed or finished download.
                                let _ = finished.send(attempt);
                            });
                        }
                    }
                    BackendCommand::CancelUpdateDownload => {
                        update_download.cancel();
                    }
                    BackendCommand::DisconnectDevice(endpoint) => {
                        spawn_endpoint_command(
                            &transport,
                            &endpoint_outcome_tx,
                            EndpointAction::Disconnect,
                            endpoint,
                        );
                    }
                    BackendCommand::ConnectDevice(endpoint) => {
                        send_event(
                            &events,
                            &context,
                            BackendEvent::AdbConnecting(endpoint.clone()),
                        )
                        .await;
                        spawn_endpoint_command(
                            &transport,
                            &endpoint_outcome_tx,
                            EndpointAction::Connect,
                            endpoint,
                        );
                    }
                    BackendCommand::SelectDevice(serial) => {
                        match registry.select(serial.clone()) {
                            Ok(snapshot) => send_event(&events, &context, BackendEvent::DevicesChanged(snapshot)).await,
                            Err(error) => send_event(&events, &context, BackendEvent::OperationFailed(error)).await,
                        }
                        publish_online_targets(&online_targets_tx, &registry);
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
                                online_targets_tx.subscribe(),
                            );
                        }
                    }
                    BackendCommand::LoadOverview(target) => {
                        if registry.current_online(&target).is_none() {
                            let error = stale_target_error(&target);
                            send_event(
                                &events,
                                &context,
                                BackendEvent::OverviewFailed {
                                    target,
                                    error,
                                },
                            )
                            .await;
                        } else {
                            spawn_overview_load(
                                Arc::clone(&transport),
                                target,
                                events.clone(),
                                context.clone(),
                                online_targets_tx.subscribe(),
                            );
                        }
                    }
                    BackendCommand::LoadProcesses(target) => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            load_processes(transport.as_ref(), &registry, target, &events, &context)
                                .await;
                        });
                    }
                    BackendCommand::LoadPerformance(target) => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            load_performance(
                                transport.as_ref(),
                                &registry,
                                target,
                                &events,
                                &context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::LoadApplications(target) => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            load_applications(
                                transport.as_ref(),
                                &registry,
                                target,
                                &events,
                                &context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::LoadApplicationDetails { request_id, target, package } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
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
                        });
                    }
                    BackendCommand::LoadApplicationMetadata { target, packages } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            load_application_metadata(
                                transport.as_ref(),
                                &registry,
                                target,
                                packages,
                                &events,
                                &context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::RunApplicationAction { request_id, action, target, package } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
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
                        });
                    }
                    BackendCommand::OpenShell { target, session_id, size } => {
                        pending_shells.insert(session_id);
                        spawn_open_shell(
                            Arc::clone(&transport),
                            &registry,
                            target,
                            session_id,
                            size,
                            shell_event_context.clone(),
                            shell_open_tx.clone(),
                        );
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
                        } else if pending_shells.contains(&session_id) {
                            closed_pending_shells.insert(session_id);
                        }
                    }
                    BackendCommand::CaptureScreenshot { request_id, target, format } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            capture_screenshot(
                                transport,
                                &registry,
                                request_id,
                                target,
                                format,
                                events,
                                context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::SendAiChat { request_id, prompt } => {
                        let provider = ai_provider.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            run_ai_chat(provider, request_id, prompt, events, context).await;
                        });
                    }
                    BackendCommand::ConfigureAi(settings) => {
                        configure_ai(&mut ai_provider, settings, &events, &context).await;
                    }
                    BackendCommand::ListDirectory { request_id, target, path } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            list_directory(
                                transport.as_ref(),
                                &registry,
                                request_id,
                                target,
                                path,
                                &events,
                                &context,
                            )
                            .await;
                        });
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
                        pending_logcats.insert(session_id);
                        spawn_start_logcat(
                            Arc::clone(&transport),
                            &registry,
                            target,
                            session_id,
                            shell_event_context.clone(),
                            logcat_open_tx.clone(),
                        );
                    }
                    BackendCommand::StopLogcat(session_id) => {
                        // Dropping the handle kills the adb child; the session's
                        // forwarder task observes the closed channel and emits
                        // `LogcatClosed` for the UI.
                        if logcats.remove(&session_id).is_none()
                            && pending_logcats.contains(&session_id)
                        {
                            stopped_pending_logcats.insert(session_id);
                        }
                    }
                    BackendCommand::CaptureLayout { request_id, target } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            capture_layout(
                                transport,
                                &registry,
                                request_id,
                                target,
                                events,
                                context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::InstallApk {
                        request_id,
                        target,
                        apk_path,
                    } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            install_apk(
                                transport,
                                &registry,
                                request_id,
                                target,
                                apk_path,
                                events,
                                context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::ListWebviewSockets { request_id, target } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let webview_forwards = Arc::clone(&webview_forwards);
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            list_webview_sockets(
                                transport,
                                &registry,
                                webview_forwards,
                                request_id,
                                target,
                                events,
                                context,
                            )
                            .await;
                        });
                    }
                    BackendCommand::ListWebviewPages { request_id, target, socket, port } => {
                        let transport = Arc::clone(&transport);
                        let registry = registry.clone();
                        let webview_forwards = Arc::clone(&webview_forwards);
                        let events = events.clone();
                        let context = context.clone();
                        tokio::spawn(async move {
                            list_webview_pages(
                                transport,
                                &registry,
                                webview_forwards,
                                request_id,
                                target,
                                socket,
                                port,
                                events,
                                context,
                            )
                            .await;
                        });
                    }
                }
            }
        }
    }

    shutdown_backend(
        &transport,
        ShutdownState {
            shells: &mut shells,
            logcats: &mut logcats,
            mirror: &mut mirror,
            transfers: &mut transfers,
            update_download: &mut update_download,
            webview_forwards: &webview_forwards,
            shell_inputs: &shell_event_context.inputs,
        },
    )
    .await;
}

type ShellInputMap = RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>;

struct ShutdownState<'a> {
    shells: &'a mut HashMap<ShellSessionId, ActiveShell>,
    logcats: &'a mut HashMap<LogcatSessionId, ShellSessionHandle>,
    mirror: &'a mut Option<ActiveMirror>,
    transfers: &'a mut HashMap<OperationId, ActiveTransfer>,
    update_download: &'a mut update::UpdateDownloadSlot,
    webview_forwards: &'a Arc<std::sync::Mutex<Vec<WebviewForward>>>,
    shell_inputs: &'a Arc<ShellInputMap>,
}

/// Releases everything the backend still owns when the application exits:
/// interactive shells and logcat sessions are closed, transfers and a
/// running update download are cancelled, the mirror session is given a
/// bounded chance to finish its teardown, and every WebView forward is
/// removed from the device it was created on.
async fn shutdown_backend(transport: &Arc<dyn AdbTransport>, state: ShutdownState<'_>) {
    let ShutdownState {
        shells,
        logcats,
        mirror,
        transfers,
        update_download,
        webview_forwards,
        shell_inputs,
    } = state;
    if let Ok(mut inputs) = shell_inputs.write() {
        inputs.clear();
    }
    for (_, shell) in shells.drain() {
        let _ = shell.handle.close().await;
    }
    for (_, handle) in logcats.drain() {
        let _ = handle.close().await;
    }
    for active in transfers.values() {
        active.cancellation.cancel();
    }
    update_download.cancel();
    if let Some(active) = mirror.take() {
        active.cancellation.cancel();
        let _ = tokio::time::timeout(MIRROR_SHUTDOWN_TIMEOUT, active.finished.notified()).await;
    }
    let forwards = webview_forwards
        .lock()
        .map(|mut tracked| std::mem::take(&mut *tracked))
        .unwrap_or_default();
    for forward in forwards {
        let _ = transport
            .remove_forward(&forward.serial, forward.port)
            .await;
    }
}

struct ShellOpenResult {
    target: DeviceTarget,
    session_id: ShellSessionId,
    result: Result<ShellSessionHandle, BridgeError>,
}

struct LogcatOpenResult {
    target: DeviceTarget,
    session_id: LogcatSessionId,
    result: Result<ShellSessionHandle, BridgeError>,
}

/// Opens an interactive shell off the control loop so a slow `adb shell`
/// handshake cannot stall command handling or shutdown.
fn spawn_open_shell(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    session_id: ShellSessionId,
    size: ShellSize,
    shell_event_context: ShellEventContext,
    opened: mpsc::Sender<ShellOpenResult>,
) {
    let registry = registry.clone();
    tokio::spawn(async move {
        if registry.current_online(&target).is_none() {
            send_event(
                &shell_event_context.events,
                &shell_event_context.context,
                BackendEvent::ShellFailed {
                    session_id,
                    error: stale_target_error(&target),
                },
            )
            .await;
            return;
        }
        let result = transport.start_shell(&target.serial, size).await;
        // If the control loop is gone the send error owns and drops the
        // handle, cancelling the shell instead of leaking it.
        let _ = opened
            .send(ShellOpenResult {
                target,
                session_id,
                result,
            })
            .await;
    });
}

async fn register_opened_shell(
    shells: &mut HashMap<ShellSessionId, ActiveShell>,
    shell_event_context: &ShellEventContext,
    opened: ShellOpenResult,
) {
    let ShellOpenResult {
        target,
        session_id,
        result,
    } = opened;
    match result {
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

/// Opens a logcat stream off the control loop; the opened handle is
/// registered back on the control loop in [`register_opened_logcat`].
fn spawn_start_logcat(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    target: DeviceTarget,
    session_id: LogcatSessionId,
    shell_event_context: ShellEventContext,
    opened: mpsc::Sender<LogcatOpenResult>,
) {
    let registry = registry.clone();
    tokio::spawn(async move {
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
        let result = transport.start_logcat(&target.serial).await;
        let _ = opened
            .send(LogcatOpenResult {
                target,
                session_id,
                result,
            })
            .await;
    });
}

async fn register_opened_logcat(
    logcats: &mut HashMap<LogcatSessionId, ShellSessionHandle>,
    shell_event_context: &ShellEventContext,
    opened: LogcatOpenResult,
) {
    let LogcatOpenResult {
        target,
        session_id,
        result,
    } = opened;
    match result {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EndpointAction {
    Connect,
    Disconnect,
}

/// Outcome of a background endpoint connect/disconnect, including the device
/// listing taken right after a successful change so the control loop can
/// reconcile the registry without awaiting `adb` itself.
struct EndpointOutcome {
    action: EndpointAction,
    endpoint: AdbEndpoint,
    result: Result<(), BridgeError>,
    refresh: Option<Result<Vec<DeviceDescriptor>, BridgeError>>,
}

/// Runs an endpoint change and the follow-up device listing on a background
/// task. `adb connect` / `adb disconnect` may take seconds, so the control
/// loop must stay free while they run.
fn spawn_endpoint_command(
    transport: &Arc<dyn AdbTransport>,
    results: &mpsc::Sender<EndpointOutcome>,
    action: EndpointAction,
    endpoint: AdbEndpoint,
) {
    let transport = Arc::clone(transport);
    let results = results.clone();
    tokio::spawn(async move {
        let result = match action {
            EndpointAction::Connect => transport.connect_endpoint(&endpoint).await.map(|_| ()),
            EndpointAction::Disconnect => {
                transport.disconnect_endpoint(&endpoint).await.map(|_| ())
            }
        };
        let refresh = if result.is_ok() {
            Some(transport.list_devices().await)
        } else {
            None
        };
        let _ = results
            .send(EndpointOutcome {
                action,
                endpoint,
                result,
                refresh,
            })
            .await;
    });
}

struct DeviceListing {
    outcome: Result<Vec<DeviceDescriptor>, BridgeError>,
    report_errors: bool,
}

/// Asks adb for the device list on a background task and delivers the raw
/// outcome back to the control loop, which owns every registry mutation.
fn spawn_device_listing(
    transport: &Arc<dyn AdbTransport>,
    results: &mpsc::Sender<DeviceListing>,
    report_errors: bool,
) {
    let transport = Arc::clone(transport);
    let results = results.clone();
    tokio::spawn(async move {
        let outcome = transport.list_devices().await;
        let _ = results
            .send(DeviceListing {
                outcome,
                report_errors,
            })
            .await;
    });
}

async fn refresh_devices(
    transport: &Arc<dyn AdbTransport>,
    registry: &mut DeviceRegistry,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    online_targets: &tokio::sync::watch::Sender<Vec<DeviceTarget>>,
    report_errors: bool,
) -> Result<(), BridgeError> {
    let outcome = transport.list_devices().await;
    apply_device_listing(
        transport,
        registry,
        events,
        context,
        online_targets,
        outcome,
        report_errors,
    )
    .await
}

async fn apply_device_listing(
    transport: &Arc<dyn AdbTransport>,
    registry: &mut DeviceRegistry,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    online_targets: &tokio::sync::watch::Sender<Vec<DeviceTarget>>,
    outcome: Result<Vec<DeviceDescriptor>, BridgeError>,
    report_errors: bool,
) -> Result<(), BridgeError> {
    // Capture the selected online target before reconciling: only a target
    // that appeared or changed generation (reconnect, offline → online) needs
    // a fresh overview. The background poll must not re-fetch it every few
    // seconds, which would keep interrupting the panels with a spinner.
    let previous_target = registry.current_online_target();
    match outcome {
        Ok(devices) => {
            let snapshot = registry.reconcile(devices);
            publish_online_targets(online_targets, registry);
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
                    online_targets.subscribe(),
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

/// Records which targets are currently online so in-flight overview tasks can
/// tell whether the connection they were started for still exists.
fn publish_online_targets(
    online_targets: &tokio::sync::watch::Sender<Vec<DeviceTarget>>,
    registry: &DeviceRegistry,
) {
    let snapshot = registry.snapshot();
    let online = snapshot
        .devices
        .iter()
        .filter(|record| record.descriptor.state.is_online())
        .map(fadb_domain::DeviceRecord::target)
        .collect::<Vec<_>>();
    online_targets.send_replace(online);
}

fn target_is_online(
    online_targets: &tokio::sync::watch::Receiver<Vec<DeviceTarget>>,
    target: &DeviceTarget,
) -> bool {
    online_targets.borrow().contains(target)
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
    online_targets: tokio::sync::watch::Receiver<Vec<DeviceTarget>>,
) {
    tokio::spawn(async move {
        // The request may arrive after its connection was already replaced;
        // never start work for a target that is no longer online.
        if !target_is_online(&online_targets, &target) {
            return;
        }
        send_event(
            &events,
            &context,
            BackendEvent::OverviewLoading(target.clone()),
        )
        .await;
        let result = transport.device_overview(&target.serial).await;
        // A late result must not resurrect the loading state of a connection
        // that has since gone away, been replaced, or reconnected.
        if !target_is_online(&online_targets, &target) {
            return;
        }
        match result {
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
            Err(error) => {
                send_event(
                    &events,
                    &context,
                    BackendEvent::OverviewFailed { target, error },
                )
                .await;
            }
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

/// A failed backend event reduced to the fields that are safe to log.
struct FailureLog<'a> {
    operation: &'static str,
    target: Option<&'a DeviceTarget>,
    error: &'a BridgeError,
}

/// Extracts the failure carried by `event`, if any. Progress and streaming
/// events return `None`, keeping the hot paths quiet while every failure
/// leaves a trace even when the panel that would show it is closed.
fn failure_log(event: &BackendEvent) -> Option<FailureLog<'_>> {
    let (operation, target, error) = match event {
        BackendEvent::AdbUnavailable(error) => ("adb", None, error),
        BackendEvent::AdbConnectFailed { error, .. } => ("adb.connect", None, error),
        BackendEvent::OverviewFailed { target, error } => ("device.overview", Some(target), error),
        BackendEvent::ProcessesFailed { target, error } => {
            ("device.processes", Some(target), error)
        }
        BackendEvent::PerformanceFailed { target, error } => {
            ("device.performance", Some(target), error)
        }
        BackendEvent::ApplicationsFailed { target, error } => {
            ("device.applications", Some(target), error)
        }
        BackendEvent::ApplicationDetailsFailed { target, error, .. } => {
            ("application.details", Some(target), error)
        }
        BackendEvent::ApplicationActionFailed { target, error, .. } => {
            ("application.action", Some(target), error)
        }
        BackendEvent::ApkInstallFailed { target, error, .. } => {
            ("application.install", Some(target), error)
        }
        BackendEvent::PairFailed { error, .. } => ("adb.pair", None, error),
        BackendEvent::TcpIpFailed { error, .. } => ("adb.tcpip", None, error),
        BackendEvent::MdnsFailed { error } => ("adb.mdns", None, error),
        BackendEvent::MirrorFailed { target, error, .. } => ("mirror", Some(target), error),
        BackendEvent::MirrorRecordingFailed { target, error } => {
            ("mirror.record", Some(target), error)
        }
        BackendEvent::OperationFailed(error) => ("operation", None, error),
        BackendEvent::ShellFailed { error, .. } => ("shell", None, error),
        BackendEvent::LogcatFailed { error, .. } => ("logcat", None, error),
        BackendEvent::LayoutFailed { target, error, .. } => ("layout", Some(target), error),
        BackendEvent::WebviewFailed { target, error, .. } => ("webview", Some(target), error),
        BackendEvent::ScreenshotFailed { target, error, .. } => ("screenshot", Some(target), error),
        BackendEvent::AiChatFailed { error, .. } => ("ai.chat", None, error),
        BackendEvent::DirectoryFailed { target, error, .. } => ("files.list", Some(target), error),
        BackendEvent::FileTransferFailed { target, error, .. } => {
            ("files.transfer", Some(target), error)
        }
        BackendEvent::FileMutationFailed { target, error, .. } => {
            ("files.mutation", Some(target), error)
        }
        BackendEvent::UpdateChecked(Err(error)) => ("update.check", None, error),
        BackendEvent::UpdateDownloadFinished(Err(error)) => ("update.download", None, error),
        _ => return None,
    };
    Some(FailureLog {
        operation,
        target,
        error,
    })
}

/// Caps how much of an error detail reaches the log file: adb and provider
/// messages can carry a whole stderr dump or response body.
const MAX_LOGGED_DETAIL_CHARS: usize = 400;

/// One-line form of an error detail for the diagnostic log: control characters
/// (line breaks, tabs, escape sequences) become spaces and very long details
/// are truncated on a character boundary.
fn log_detail(detail: &str) -> String {
    let mut result = String::with_capacity(detail.len().min(MAX_LOGGED_DETAIL_CHARS * 2));
    let truncated = detail.chars().count() > MAX_LOGGED_DETAIL_CHARS;
    for character in detail.chars().take(MAX_LOGGED_DETAIL_CHARS) {
        result.push(if character.is_control() {
            ' '
        } else {
            character
        });
    }
    if truncated {
        result.push('…');
    }
    result
}

/// Writes one warning line for a failed backend event. Only the classification
/// fields are recorded: command arguments, shell transcripts, prompts and
/// provider credentials never reach the diagnostic log through this path.
fn log_failure(event: &BackendEvent) {
    let Some(failure) = failure_log(event) else {
        return;
    };
    let detail = log_detail(&failure.error.detail);
    if let Some(target) = failure.target {
        warn!(
            operation = failure.operation,
            code = ?failure.error.code,
            key = %failure.error.message_key,
            serial = %target.serial,
            generation = target.generation,
            detail = %detail,
            "backend operation failed"
        );
    } else {
        warn!(
            operation = failure.operation,
            code = ?failure.error.code,
            key = %failure.error.message_key,
            detail = %detail,
            "backend operation failed"
        );
    }
}

pub(crate) async fn send_event(
    sender: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
    event: BackendEvent,
) {
    log_failure(&event);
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

#[cfg(test)]
mod failure_log_tests {
    use fadb_domain::{
        BackendEvent, BridgeError, DeviceSerial, DeviceTarget, ErrorCode, OperationId, RemotePath,
    };

    use super::{MAX_LOGGED_DETAIL_CHARS, failure_log, log_detail};

    fn target(generation: u64) -> DeviceTarget {
        let serial = DeviceSerial::new("FAKE-PIXEL-001").expect("constant fake serial is valid");
        DeviceTarget::new(serial, generation)
    }

    #[test]
    fn failure_log_binds_the_operation_and_its_device_target() {
        let target = target(3);
        let error = BridgeError::new(ErrorCode::TimedOut, "files.list_timeout", "timed out");
        let event = BackendEvent::DirectoryFailed {
            request_id: OperationId::new(),
            target: target.clone(),
            path: RemotePath::new("/sdcard").expect("valid remote path"),
            error: error.clone(),
        };

        let failure = failure_log(&event).expect("a directory failure is logged");
        assert_eq!(failure.operation, "files.list");
        assert_eq!(failure.target, Some(&target));
        assert_eq!(failure.error, &error);
    }

    #[test]
    fn failure_log_ignores_events_without_an_error() {
        assert!(
            failure_log(&BackendEvent::AiUnavailable {
                reason: "none".into()
            })
            .is_none()
        );
    }

    #[test]
    fn failure_log_recognizes_the_error_inside_result_events() {
        let error = BridgeError::new(ErrorCode::Internal, "update.check_failed", "offline");
        let checked = BackendEvent::UpdateChecked(Err(error.clone()));
        let failure = failure_log(&checked).expect("a failed update check is logged");
        assert_eq!(failure.operation, "update.check");
        assert_eq!(failure.target, None);
        assert_eq!(failure.error, &error);

        let finished = BackendEvent::UpdateDownloadFinished(Err(error));
        let failure = failure_log(&finished).expect("a failed update download is logged");
        assert_eq!(failure.operation, "update.download");
    }

    #[test]
    fn log_detail_collapses_control_characters() {
        assert_eq!(
            log_detail("line one\nline two\tend"),
            "line one line two end"
        );
    }

    #[test]
    fn log_detail_truncates_on_a_character_boundary() {
        let long = "中".repeat(MAX_LOGGED_DETAIL_CHARS + 5);
        let logged = log_detail(&long);
        assert_eq!(logged.chars().count(), MAX_LOGGED_DETAIL_CHARS + 1);
        assert!(logged.ends_with('…'));
        let short = "short detail";
        assert_eq!(log_detail(short), short);
    }
}
