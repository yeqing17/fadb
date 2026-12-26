//! Backend lifecycle: the handle that owns the backend thread, and the
//! shutdown routine that releases every resource the backend still holds.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    thread,
    time::Duration,
};

use eframe::egui;
use fadb_adb::{AdbTransport, ShellSessionHandle};
use fadb_domain::{
    BackendCommand, BackendEvent, BridgeError, ErrorCode, LogcatSessionId, OperationId,
    ShellSessionId,
};
use tokio::{runtime::Builder, sync::mpsc};
use tokio_util::sync::CancellationToken;

use super::files::ActiveTransfer;
use super::mirror::ActiveMirror;
use super::shell::ActiveShell;
use super::update;
use super::webview::WebviewForward;
use super::{CHANNEL_CAPACITY, MirrorFrameBuffer, run_backend};

/// How long the window waits on exit for the backend to release its
/// resources before the process is allowed to end anyway.
const BACKEND_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// How long shutdown waits for the mirror task to close its shell and
/// forward after its cancellation token is fired.
const MIRROR_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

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
                    ErrorCode::Internal,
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

type ShellInputMap = RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>;

pub(super) struct ShutdownState<'a> {
    pub(super) shells: &'a mut HashMap<ShellSessionId, ActiveShell>,
    pub(super) logcats: &'a mut HashMap<LogcatSessionId, ShellSessionHandle>,
    pub(super) mirror: &'a mut Option<ActiveMirror>,
    pub(super) transfers: &'a mut HashMap<OperationId, ActiveTransfer>,
    pub(super) update_download: &'a mut update::UpdateDownloadSlot,
    pub(super) webview_forwards: &'a Arc<std::sync::Mutex<Vec<WebviewForward>>>,
    pub(super) shell_inputs: &'a Arc<ShellInputMap>,
}

/// Releases everything the backend still owns when the application exits:
/// interactive shells and logcat sessions are closed, transfers and a
/// running update download are cancelled, the mirror session is given a
/// bounded chance to finish its teardown, and every WebView forward is
/// removed from the device it was created on.
pub(super) async fn shutdown_backend(transport: &Arc<dyn AdbTransport>, state: ShutdownState<'_>) {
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
