//! Interactive Shell and Logcat session handling: off-loop session handshakes,
//! registration, input routing and output batching.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use eframe::egui;
use fadb_adb::{AdbTransport, ShellSessionHandle};
use fadb_device::DeviceRegistry;
use fadb_domain::{
    BackendEvent, BridgeError, DeviceTarget, LogcatSessionId, ShellSessionId, ShellSize,
};
use tokio::sync::mpsc;

use super::{send_event, stale_target_error};

/// Upper bound of output chunks merged into one `ShellOutput`/`LogcatOutput`
/// event so a chatty stream cannot starve the event loop.
const MAX_SHELL_OUTPUT_BATCH_CHUNKS: usize = 8;
/// How long coalescing waits for more chunks after the first one arrives.
const SHELL_OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(8);

pub(super) struct ShellOpenResult {
    pub(super) target: DeviceTarget,
    pub(super) session_id: ShellSessionId,
    pub(super) result: Result<ShellSessionHandle, BridgeError>,
}

pub(super) struct LogcatOpenResult {
    pub(super) target: DeviceTarget,
    pub(super) session_id: LogcatSessionId,
    pub(super) result: Result<ShellSessionHandle, BridgeError>,
}

/// Opens an interactive shell off the control loop so a slow `adb shell`
/// handshake cannot stall command handling or shutdown.
pub(super) fn spawn_open_shell(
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

pub(super) async fn register_opened_shell(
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

pub(super) fn remove_shell_input(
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
pub(super) fn spawn_start_logcat(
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

pub(super) async fn register_opened_logcat(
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

pub(super) struct ActiveShell {
    pub(super) handle: ShellSessionHandle,
}

#[derive(Clone)]
pub(super) struct ShellEventContext {
    pub(super) events: mpsc::Sender<BackendEvent>,
    pub(super) context: egui::Context,
    pub(super) inputs: Arc<RwLock<HashMap<ShellSessionId, mpsc::Sender<Vec<u8>>>>>,
}
