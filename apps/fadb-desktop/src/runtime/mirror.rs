//! Screen mirroring (scrcpy): mirror session lifecycle, recording and
//! stream error mapping.

use std::{path::PathBuf, sync::Arc, time::Duration};

use eframe::egui;
use fadb_adb::{AdbTransport, ShellSessionHandle};
use fadb_device::DeviceRegistry;
use fadb_domain::{
    BackendEvent, BridgeError, DeviceSerial, DeviceTarget, ErrorCode, OperationId, OverwritePolicy,
    RemotePath, ShellSize,
};
use fadb_scrcpy::decoder::{RgbaFrame, VideoDecoder};
use fadb_scrcpy::{
    ScrcpySessionPlan, recorder as scrcpy_recorder, server as scrcpy_server,
    session as scrcpy_session, session::SessionError,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{send_event, stale_target_error};

/// Total budget for the scrcpy server to come up and announce its video
/// stream through the forward tunnel.
const MIRROR_SERVER_TIMEOUT: Duration = Duration::from_secs(15);
/// One local connect attempt against adb's forward listener.
const MIRROR_CONNECT_ATTEMPT: Duration = Duration::from_secs(1);
/// Pause between connect attempts while the server is still booting.
const MIRROR_CONNECT_RETRY: Duration = Duration::from_millis(150);
/// Tail of the server shell output kept for surfacing startup failures.
const MIRROR_SERVER_LOG_TAIL: usize = 2_000;

/// The latest decoded mirror frame plus a monotonic counter the UI diffs to
/// detect new frames; frames never travel through the event channel.
#[derive(Default)]
pub struct MirrorFrameBuffer {
    pub frame: Option<Arc<RgbaFrame>>,
    pub decoded: u64,
}

pub(super) struct ActiveMirror {
    pub(super) cancellation: CancellationToken,
    /// `Some(path)` while a recording was requested. The session's packet
    /// loop owns the actual recorder and polls this flag between packets;
    /// the file is written and announced by the session task.
    pub(super) recording: Arc<std::sync::Mutex<Option<PathBuf>>>,
    /// Notified by the session task once it has released its shell and
    /// forward; shutdown waits on it before the backend thread exits.
    pub(super) finished: Arc<tokio::sync::Notify>,
}

/// Starts the single mirror session; a running session is stopped first so
/// there is never more than one active mirror.
#[allow(clippy::too_many_arguments)]
pub(super) async fn start_mirror(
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
    // Only a valid request may stop the current session; a stale target
    // must not tear down a mirror that is still running for another device.
    stop_mirror(mirror);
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
    let finished = Arc::new(tokio::sync::Notify::new());
    let session_finished = Arc::clone(&finished);
    let session_events = events.clone();
    let session_context = context.clone();
    *mirror = Some(ActiveMirror {
        cancellation: cancellation.clone(),
        recording: Arc::clone(&recording),
        finished,
    });
    tokio::spawn(async move {
        run_mirror_session(
            transport,
            target,
            request_id,
            args,
            socket,
            cancellation,
            recording,
            mirror_frames,
            session_events,
            session_context,
        )
        .await;
        session_finished.notify_one();
    });
}

pub(super) fn stop_mirror(mirror: &mut Option<ActiveMirror>) {
    if let Some(active) = mirror.take() {
        // The session task observes the cancellation, tears the server down,
        // and reports MirrorStopped; nothing to await here.
        active.cancellation.cancel();
    }
}

/// Records the running mirror session to `./recordings/fadb-<ts>.mp4`
/// (same convention as the screenshot panel). The session picks the request
/// up between packets and announces the file only when recording stops.
pub(super) async fn start_mirror_recording(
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

    // Build the decoder before the launch acquires any session resource. A
    // decoder that cannot be created then leaves no forwarded port and no
    // server shell behind. Creating it after the startup used to return early
    // with both still alive until the device disconnected.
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
    release_mirror_resources(&transport, &serial, port, shell).await;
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

/// Releases the transport-side resources owned by a started mirror session:
/// closes the server shell (killing the app_process running inside it) and
/// removes the local forward pointing at the server socket.
async fn release_mirror_resources(
    transport: &Arc<dyn AdbTransport>,
    serial: &DeviceSerial,
    port: u16,
    shell: ShellSessionHandle,
) {
    let _ = shell.close().await;
    let _ = transport.remove_forward(serial, port).await;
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

#[cfg(test)]
mod mirror_lifecycle_tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use fadb_adb::{AdbTransport, ShellSessionHandle};
    use fadb_domain::DeviceSerial;
    use fadb_test_support::FakeAdbTransport;

    use super::release_mirror_resources;

    #[tokio::test]
    async fn releasing_a_mirror_session_closes_the_shell_and_removes_the_forward() {
        let fake = FakeAdbTransport::default();
        let transport: Arc<dyn AdbTransport> = Arc::new(fake.clone());
        let serial = DeviceSerial::new("FAKE-PIXEL-001").expect("constant fake serial is valid");
        let handler_stopped = Arc::new(AtomicBool::new(false));
        let observed = Arc::clone(&handler_stopped);
        let shell =
            ShellSessionHandle::from_handler(move |_input, _output, cancellation| async move {
                cancellation.cancelled().await;
                observed.store(true, Ordering::SeqCst);
                Ok(Some(0))
            });

        release_mirror_resources(&transport, &serial, 41234, shell).await;

        assert!(
            handler_stopped.load(Ordering::SeqCst),
            "closing the mirror session must stop the server shell"
        );
        // `spawn_remove_forward` detaches the adb call; yield to the runtime
        // instead of assuming it ran synchronously.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !fake.removed_forward_ports().contains(&41234) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the local forward must be removed when the mirror session ends"
            );
            tokio::task::yield_now().await;
        }
    }
}
