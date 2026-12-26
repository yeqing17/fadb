//! Cross-crate fake backend flows.
//!
//! These tests start the real desktop runtime loop on an injected
//! [`FakeAdbTransport`] and interact with it only through typed commands and
//! events, so they cover the whole command -> device -> event path without a
//! real device or a real ADB executable.

use std::sync::Arc;
use std::time::Duration;

use fadb::runtime::RuntimeBridge;
use fadb_adb::AdbTransport;
use fadb_domain::{
    AdbEndpoint, BackendCommand, BackendEvent, BridgeError, DeviceRecord, DeviceSerial,
    DeviceSnapshot, DeviceState, DeviceTarget, DirectoryListing, ErrorCode, LogcatSessionId,
    OperationId, RemotePath, ShellSessionId, ShellSize,
};
use fadb_test_support::{FakeAdbTransport, FakeFault, FakeOperation};

const EVENT_TIMEOUT: Duration = Duration::from_secs(5);
const QUIET_WINDOW: Duration = Duration::from_millis(250);

fn serial() -> DeviceSerial {
    DeviceSerial::new("FAKE-PIXEL-001").expect("fixture serial is valid")
}

fn start(transport: &Arc<FakeAdbTransport>) -> RuntimeBridge {
    let injected: Arc<dyn AdbTransport> = transport.clone();
    RuntimeBridge::spawn_with_transport(eframe::egui::Context::default(), injected)
}

fn record_for<'a>(snapshot: &'a DeviceSnapshot, serial: &DeviceSerial) -> &'a DeviceRecord {
    snapshot
        .devices
        .iter()
        .find(|record| &record.descriptor.serial == serial)
        .expect("fixture device is present")
}

async fn next_matching<F>(bridge: &mut RuntimeBridge, mut matches: F) -> BackendEvent
where
    F: FnMut(&BackendEvent) -> bool,
{
    let deadline = tokio::time::Instant::now() + EVENT_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, bridge.next_event())
            .await
            .expect("timed out waiting for a matching backend event")
            .expect("backend event channel is still open");
        if matches(&event) {
            return event;
        }
    }
}

#[tokio::test]
async fn a_held_endpoint_connect_does_not_block_other_commands() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let endpoint = AdbEndpoint::new("192.168.1.20", 5555).expect("valid endpoint");

    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::ConnectEndpoint,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    bridge
        .try_send(BackendCommand::ConnectDevice(endpoint.clone()))
        .expect("queue ConnectDevice");
    next_matching(
        &mut bridge,
        |event| matches!(event, BackendEvent::AdbConnecting(connecting) if *connecting == endpoint),
    )
    .await;

    // While `adb connect` is still stuck inside the transport, the control
    // loop keeps serving unrelated commands.
    bridge
        .try_send(BackendCommand::SelectDevice(Some(serial.clone())))
        .expect("queue SelectDevice");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::DevicesChanged(snapshot)
                if snapshot.selected.as_ref() == Some(&serial)
        )
    })
    .await;

    gate.notify_one();
    next_matching(
        &mut bridge,
        |event| matches!(event, BackendEvent::AdbConnected(connected) if *connected == endpoint),
    )
    .await;
}

#[tokio::test]
async fn endpoint_command_failures_are_reported() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let _ = initial_snapshot(&mut bridge).await;
    let endpoint = AdbEndpoint::new("192.168.1.20", 5555).expect("valid endpoint");
    transport.inject_fault(
        FakeOperation::DisconnectEndpoint,
        FakeFault::Fail(BridgeError::new(
            ErrorCode::AdbFailed,
            "adb.disconnect_failed",
            "injected disconnect failure",
        )),
    );
    bridge
        .try_send(BackendCommand::DisconnectDevice(endpoint))
        .expect("queue DisconnectDevice");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::OperationFailed(error)
                if error.message_key == "adb.disconnect_failed"
        )
    })
    .await;
}

async fn initial_snapshot(bridge: &mut RuntimeBridge) -> DeviceSnapshot {
    match next_matching(bridge, |event| {
        matches!(event, BackendEvent::DevicesChanged(_))
    })
    .await
    {
        BackendEvent::DevicesChanged(snapshot) => snapshot,
        other => panic!("expected DevicesChanged, got {other:?}"),
    }
}

/// Selects the fixture device and waits until the selection and its overview
/// load have completed, returning the selected target of that snapshot.
async fn select_and_load(bridge: &mut RuntimeBridge, serial: &DeviceSerial) -> DeviceTarget {
    bridge
        .try_send(BackendCommand::SelectDevice(Some(serial.clone())))
        .expect("queue SelectDevice");
    let snapshot = match next_matching(bridge, |event| {
        matches!(
            event,
            BackendEvent::DevicesChanged(snapshot)
                if snapshot.selected.as_ref() == Some(serial)
        )
    })
    .await
    {
        BackendEvent::DevicesChanged(snapshot) => snapshot,
        other => panic!("expected DevicesChanged, got {other:?}"),
    };
    let target = record_for(&snapshot, serial).target();
    next_matching(bridge, |event| {
        matches!(event, BackendEvent::OverviewLoaded { target: loaded, .. } if *loaded == target)
    })
    .await;
    target
}

async fn add_second_device(transport: &FakeAdbTransport) -> DeviceSerial {
    let source = serial();
    let devices = transport.list_devices().await.expect("fake lists devices");
    let mut descriptor = devices
        .into_iter()
        .find(|device| device.serial == source)
        .expect("fixture device exists");
    let second = DeviceSerial::new("FAKE-PIXEL-002").expect("serial is valid");
    descriptor.serial = second.clone();
    descriptor.transport_id = Some(2);
    let overview = transport
        .device_overview(&source)
        .await
        .expect("fake overview exists");
    transport.add_device(descriptor, overview).await;
    second
}

#[tokio::test]
async fn startup_reports_devices_without_selecting_one() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);

    let ready = next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::AdbReady { .. })
    })
    .await;
    assert!(matches!(
        ready,
        BackendEvent::AdbReady { ref path, .. } if path == "injected://transport"
    ));

    let snapshot = initial_snapshot(&mut bridge).await;
    assert_eq!(snapshot.devices.len(), 1);
    assert!(snapshot.devices[0].descriptor.state.is_online());
    assert_eq!(snapshot.selected, None);
}

#[tokio::test]
async fn empty_device_list_is_reported_without_selection() {
    let transport = Arc::new(FakeAdbTransport::default());
    transport.remove_device(&serial()).await;
    let mut bridge = start(&transport);

    let snapshot = initial_snapshot(&mut bridge).await;
    assert!(snapshot.devices.is_empty());
    assert_eq!(snapshot.selected, None);
}

#[tokio::test]
async fn selecting_a_device_loads_its_overview_for_the_selected_target() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;

    let target = select_and_load(&mut bridge, &serial).await;
    assert_eq!(target.serial, serial);
    assert!(target.generation > 0);
}

#[tokio::test]
async fn commands_are_bound_to_the_selected_device_target() {
    let transport = Arc::new(FakeAdbTransport::default());
    let second = add_second_device(&transport).await;
    let mut bridge = start(&transport);
    let _ = initial_snapshot(&mut bridge).await;

    let target = select_and_load(&mut bridge, &second).await;
    assert_eq!(target.serial, second);

    bridge
        .try_send(BackendCommand::LoadProcesses(target.clone()))
        .expect("queue LoadProcesses");
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ProcessesLoaded(snapshot) if snapshot.target == target)
    })
    .await
    {
        BackendEvent::ProcessesLoaded(snapshot) => {
            assert_eq!(snapshot.target, target);
            assert_eq!(snapshot.processes.len(), 2);
            assert_eq!(snapshot.processes[1].name, "com.fadb.fake");
        }
        other => panic!("expected ProcessesLoaded, got {other:?}"),
    }
}

#[tokio::test]
async fn injected_failure_surfaces_as_a_target_scoped_overview_error() {
    let transport = Arc::new(FakeAdbTransport::default());
    transport.inject_fault(
        FakeOperation::DeviceOverview,
        FakeFault::Fail(BridgeError::new(ErrorCode::TimedOut, "adb.timed_out", "5s")),
    );
    let mut bridge = start(&transport);
    let serial = serial();
    let snapshot = initial_snapshot(&mut bridge).await;
    let target = record_for(&snapshot, &serial).target();

    bridge
        .try_send(BackendCommand::SelectDevice(Some(serial)))
        .expect("queue SelectDevice");
    let failed = next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::OverviewFailed { target: failed, .. } if *failed == target
        )
    })
    .await;
    match failed {
        BackendEvent::OverviewFailed {
            target: failed,
            error,
        } => {
            assert_eq!(failed, target);
            assert_eq!(error.code, ErrorCode::TimedOut);
            assert_eq!(error.message_key, "adb.timed_out");
            assert_eq!(error.detail, "5s");
        }
        other => panic!("expected OverviewFailed, got {other:?}"),
    }
}

#[tokio::test]
async fn late_overview_result_from_a_disconnected_device_is_dropped() {
    let transport = Arc::new(FakeAdbTransport::default());
    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::DeviceOverview,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    let mut bridge = start(&transport);
    let serial = serial();
    let snapshot = initial_snapshot(&mut bridge).await;
    let target = record_for(&snapshot, &serial).target();

    bridge
        .try_send(BackendCommand::SelectDevice(Some(serial.clone())))
        .expect("queue SelectDevice");
    next_matching(
        &mut bridge,
        |event| matches!(event, BackendEvent::OverviewLoading(loading) if *loading == target),
    )
    .await;

    transport
        .set_state(&serial, DeviceState::Offline)
        .await
        .expect("fixture device exists");
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::DevicesChanged(snapshot)
                if snapshot
                    .devices
                    .iter()
                    .any(|record| record.descriptor.serial == serial && !record.descriptor.state.is_online())
        )
    })
    .await;

    gate.notify_one();
    // The held task returns the overview it computed before the disconnect.
    // The runtime must drop it instead of publishing it for the old target.
    let deadline = tokio::time::Instant::now() + QUIET_WINDOW;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, bridge.next_event()).await {
            Ok(Some(event)) => assert!(
                !matches!(
                    event,
                    BackendEvent::OverviewLoaded { .. } | BackendEvent::OverviewFailed { .. }
                ),
                "stale overview event was published: {event:?}"
            ),
            Ok(None) | Err(_) => break,
        }
    }
}

#[tokio::test]
async fn reconnected_device_rejects_commands_for_the_old_generation() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let old_target = select_and_load(&mut bridge, &serial).await;

    transport
        .set_state(&serial, DeviceState::Offline)
        .await
        .expect("fixture device exists");
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::DevicesChanged(snapshot)
                if snapshot
                    .devices
                    .iter()
                    .any(|record| record.descriptor.serial == serial && !record.descriptor.state.is_online())
        )
    })
    .await;

    transport
        .set_state(&serial, DeviceState::Online)
        .await
        .expect("fixture device exists");
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");
    let snapshot = match next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::DevicesChanged(snapshot)
                if snapshot
                    .devices
                    .iter()
                    .any(|record| record.descriptor.serial == serial && record.descriptor.state.is_online())
        )
    })
    .await
    {
        BackendEvent::DevicesChanged(snapshot) => snapshot,
        other => panic!("expected DevicesChanged, got {other:?}"),
    };
    let new_target = record_for(&snapshot, &serial).target();
    assert_ne!(new_target.generation, old_target.generation);

    bridge
        .try_send(BackendCommand::LoadProcesses(old_target.clone()))
        .expect("queue stale LoadProcesses");
    let stale_processes = next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::ProcessesFailed { target, .. } if *target == old_target
        )
    })
    .await;
    match stale_processes {
        BackendEvent::ProcessesFailed { target, error } => {
            assert_eq!(target, old_target);
            assert_eq!(error.code, ErrorCode::DeviceUnavailable);
            assert_eq!(error.message_key, "device.target_stale");
        }
        other => panic!("expected ProcessesFailed, got {other:?}"),
    }

    bridge
        .try_send(BackendCommand::LoadOverview(old_target.clone()))
        .expect("queue stale LoadOverview");
    let stale_overview = next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::OverviewFailed { target, .. } if *target == old_target
        )
    })
    .await;
    match stale_overview {
        BackendEvent::OverviewFailed { target, error } => {
            assert_eq!(target, old_target);
            assert_eq!(error.code, ErrorCode::DeviceUnavailable);
            assert_eq!(error.message_key, "device.target_stale");
        }
        other => panic!("expected OverviewFailed, got {other:?}"),
    }

    bridge
        .try_send(BackendCommand::LoadProcesses(new_target.clone()))
        .expect("queue LoadProcesses for the reconnected target");
    let loaded = next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ProcessesLoaded(snapshot) if snapshot.target == new_target)
    })
    .await;
    match loaded {
        BackendEvent::ProcessesLoaded(snapshot) => assert_eq!(snapshot.target, new_target),
        other => panic!("expected ProcessesLoaded, got {other:?}"),
    }
}

#[tokio::test]
async fn directory_listing_reports_injected_failures_and_missing_paths() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial()).await;

    let private = RemotePath::new("/sdcard/Private").expect("valid path");
    transport.inject_fault(
        FakeOperation::ListDirectory,
        FakeFault::Fail(BridgeError::new(
            ErrorCode::PermissionDenied,
            "file.permission_denied",
            "/sdcard/Private",
        )),
    );
    let request = OperationId::new();
    bridge
        .try_send(BackendCommand::ListDirectory {
            request_id: request,
            target: target.clone(),
            path: private.clone(),
        })
        .expect("queue ListDirectory");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::DirectoryLoading { request_id, path, .. }
                if *request_id == request && *path == private
        )
    })
    .await;
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::DirectoryFailed { request_id, .. } if *request_id == request)
    })
    .await
    {
        BackendEvent::DirectoryFailed {
            target: failed,
            path,
            error,
            ..
        } => {
            assert_eq!(failed, target);
            assert_eq!(path, private);
            assert_eq!(error.code, ErrorCode::PermissionDenied);
            assert_eq!(error.message_key, "file.permission_denied");
        }
        other => panic!("expected DirectoryFailed, got {other:?}"),
    }

    let missing = RemotePath::new("/sdcard/NoSuchFolder").expect("valid path");
    let request = OperationId::new();
    bridge
        .try_send(BackendCommand::ListDirectory {
            request_id: request,
            target: target.clone(),
            path: missing.clone(),
        })
        .expect("queue ListDirectory for a missing path");
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::DirectoryFailed { request_id: failed, .. } if *failed == request)
    })
    .await
    {
        BackendEvent::DirectoryFailed { path, error, .. } => {
            assert_eq!(path, missing);
            assert_eq!(error.code, ErrorCode::PathNotFound);
            assert_eq!(error.message_key, "file.path_not_found");
        }
        other => panic!("expected DirectoryFailed, got {other:?}"),
    }

    let existing = RemotePath::new("/sdcard/Download").expect("valid path");
    let request = OperationId::new();
    bridge
        .try_send(BackendCommand::ListDirectory {
            request_id: request,
            target,
            path: existing.clone(),
        })
        .expect("queue ListDirectory for an existing directory");
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::DirectoryLoaded { request_id: loaded, .. } if *loaded == request)
    })
    .await
    {
        BackendEvent::DirectoryLoaded { listing, .. } => {
            let DirectoryListing {
                directory, entries, ..
            } = listing;
            assert_eq!(directory, existing);
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.name == "example.txt" && entry.path.as_str().ends_with("example.txt"))
            );
        }
        other => panic!("expected DirectoryLoaded, got {other:?}"),
    }
}

#[tokio::test]
async fn injected_device_list_failure_is_reported_once_and_cleared() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let _ = initial_snapshot(&mut bridge).await;

    transport.inject_fault(
        FakeOperation::ListDevices,
        FakeFault::Fail(BridgeError::new(
            ErrorCode::AdbFailed,
            "adb.devices.failed",
            "list failed",
        )),
    );
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::OperationFailed(_))
    })
    .await
    {
        BackendEvent::OperationFailed(error) => {
            assert_eq!(error.code, ErrorCode::AdbFailed);
            assert_eq!(error.message_key, "adb.devices.failed");
        }
        other => panic!("expected OperationFailed, got {other:?}"),
    }

    // The fault was one-shot; the next refresh reports the device list again.
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");
    let snapshot = initial_snapshot(&mut bridge).await;
    assert_eq!(snapshot.devices.len(), 1);
}

#[tokio::test]
async fn held_device_query_does_not_block_other_commands() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial).await;

    // The next process listing hangs on this gate until the test releases it.
    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::ListProcesses,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    bridge
        .try_send(BackendCommand::LoadProcesses(target.clone()))
        .expect("queue LoadProcesses");
    next_matching(
        &mut bridge,
        |event| matches!(event, BackendEvent::ProcessesLoading(loading) if *loading == target),
    )
    .await;

    // While the process listing is still stuck inside the transport, the
    // control loop must keep serving unrelated commands.
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::DevicesChanged(_))
    })
    .await
    {
        BackendEvent::DevicesChanged(snapshot) => assert_eq!(snapshot.devices.len(), 1),
        other => panic!("expected DevicesChanged, got {other:?}"),
    }

    // Releasing the gate lets the held request finish on its own task.
    gate.notify_one();
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ProcessesLoaded(snapshot) if snapshot.target == target)
    })
    .await
    {
        BackendEvent::ProcessesLoaded(snapshot) => {
            assert_eq!(snapshot.target, target);
            assert_eq!(snapshot.processes.len(), 2);
        }
        other => panic!("expected ProcessesLoaded, got {other:?}"),
    }
}

/// Serves a minimal Chrome DevTools `/json/list` response on an ephemeral
/// loopback port so the runtime's real HTTP fetch can succeed in tests.
fn serve_devtools_pages() -> u16 {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind devtools fixture");
    let port = listener.local_addr().expect("fixture address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let body = r#"[{"title":"Fake page","url":"https://example.test/","type":"page","webSocketDebuggerUrl":"ws://127.0.0.1/devtools/page/1"}]"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(response.as_bytes());
        }
    });
    port
}

#[tokio::test]
async fn webview_forward_is_removed_from_the_device_it_was_created_on() {
    let transport = Arc::new(FakeAdbTransport::default());
    let second = add_second_device(&transport).await;
    let mut bridge = start(&transport);
    let snapshot = initial_snapshot(&mut bridge).await;
    assert_eq!(snapshot.devices.len(), 2);

    let first = serial();
    let first_target = select_and_load(&mut bridge, &first).await;
    let second_target = select_and_load(&mut bridge, &second).await;

    let port = serve_devtools_pages();
    bridge
        .try_send(BackendCommand::ListWebviewPages {
            request_id: OperationId::new(),
            target: first_target.clone(),
            socket: "com.android.chrome_devtools_remote".to_owned(),
            port,
        })
        .expect("queue ListWebviewPages");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::WebviewPagesLoaded { target, port: loaded, .. }
                if *target == first_target && *loaded == port
        )
    })
    .await;

    // A socket listing for another device cleans up forwards made earlier;
    // each forward must be removed from the device it was created on.
    bridge
        .try_send(BackendCommand::ListWebviewSockets {
            request_id: OperationId::new(),
            target: second_target.clone(),
        })
        .expect("queue ListWebviewSockets");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::WebviewSocketsLoaded { target, .. } if *target == second_target
        )
    })
    .await;

    let deadline = tokio::time::Instant::now() + EVENT_TIMEOUT;
    loop {
        let removed = transport.removed_forwards();
        if removed.contains(&(first.clone(), port)) {
            assert!(
                !removed
                    .iter()
                    .any(|(serial, removed_port)| serial == &second && *removed_port == port),
                "forward must not be removed from the other device: {removed:?}"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "forward was not removed from its device: {removed:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_held_device_listing_does_not_stall_other_commands() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let _ = select_and_load(&mut bridge, &serial).await;

    // The next device listing hangs on this gate until the test releases it.
    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::ListDevices,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    bridge
        .try_send(BackendCommand::RefreshDevices)
        .expect("queue RefreshDevices");

    // While the refresh is still stuck inside the transport, a selection
    // command must be served and its snapshot announced to the UI.
    bridge
        .try_send(BackendCommand::SelectDevice(Some(serial.clone())))
        .expect("queue SelectDevice");
    match next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::DevicesChanged(snapshot)
                if snapshot.selected.as_ref() == Some(&serial)
        )
    })
    .await
    {
        BackendEvent::DevicesChanged(snapshot) => {
            assert_eq!(snapshot.selected.as_ref(), Some(&serial));
        }
        other => panic!("expected DevicesChanged, got {other:?}"),
    }

    // Releasing the gate lets the held listing finish on its own task.
    gate.notify_one();
    next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::DevicesChanged(snapshot) if snapshot.devices.len() == 1)
    })
    .await;
}

#[tokio::test]
async fn shutdown_closes_sessions_and_removes_webview_forwards() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial).await;

    let session_id = ShellSessionId::new();
    let size = ShellSize::new(80, 24).expect("fixture shell size is valid");
    bridge
        .try_send(BackendCommand::OpenShell {
            target: target.clone(),
            session_id,
            size,
        })
        .expect("queue OpenShell");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::ShellOpened { target: opened_target, session_id: opened }
                if *opened == session_id && *opened_target == target
        )
    })
    .await;

    let port = serve_devtools_pages();
    bridge
        .try_send(BackendCommand::ListWebviewPages {
            request_id: OperationId::new(),
            target: target.clone(),
            socket: "com.android.chrome_devtools_remote".to_owned(),
            port,
        })
        .expect("queue ListWebviewPages");
    next_matching(&mut bridge, |event| {
        matches!(
            event,
            BackendEvent::WebviewPagesLoaded { target: loaded_target, port: loaded_port, .. }
                if *loaded_target == target && *loaded_port == port
        )
    })
    .await;
    assert_eq!(transport.opened_shells(), 1);
    assert_eq!(transport.closed_shells(), 0);

    bridge.shutdown();

    assert!(
        transport
            .removed_forwards()
            .contains(&(serial.clone(), port)),
        "shutdown must remove the WebView forward from the device that created it: {:?}",
        transport.removed_forwards()
    );
    assert_eq!(
        transport.closed_shells(),
        1,
        "shutdown must close the interactive shell session"
    );
    assert!(
        bridge.try_send(BackendCommand::RefreshDevices).is_err(),
        "a shut-down bridge must not accept further commands"
    );
}

#[tokio::test]
async fn held_shell_open_does_not_block_other_commands() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial).await;

    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::StartShell,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    let session_id = ShellSessionId::new();
    let size = ShellSize::new(80, 24).expect("fixture shell size is valid");
    bridge
        .try_send(BackendCommand::OpenShell {
            target: target.clone(),
            session_id,
            size,
        })
        .expect("queue OpenShell");

    // While the `adb shell` handshake is still stuck inside the transport,
    // the control loop must keep serving unrelated commands.
    bridge
        .try_send(BackendCommand::LoadProcesses(target.clone()))
        .expect("queue LoadProcesses");
    next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ProcessesLoaded(snapshot) if snapshot.target == target)
    })
    .await;

    gate.notify_one();
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ShellOpened { session_id: opened, .. } if *opened == session_id)
    })
    .await
    {
        BackendEvent::ShellOpened {
            target: opened_target,
            session_id: opened,
        } => {
            assert_eq!(opened_target, target);
            assert_eq!(opened, session_id);
        }
        other => panic!("expected ShellOpened, got {other:?}"),
    }
    assert_eq!(transport.opened_shells(), 1);
}

#[tokio::test]
async fn held_logcat_start_does_not_block_other_commands() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial).await;

    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::StartLogcat,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    let session_id = LogcatSessionId::new();
    bridge
        .try_send(BackendCommand::StartLogcat {
            target: target.clone(),
            session_id,
        })
        .expect("queue StartLogcat");

    bridge
        .try_send(BackendCommand::LoadProcesses(target.clone()))
        .expect("queue LoadProcesses");
    next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ProcessesLoaded(snapshot) if snapshot.target == target)
    })
    .await;

    gate.notify_one();
    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::LogcatStarted { session_id: started, .. } if *started == session_id)
    })
    .await
    {
        BackendEvent::LogcatStarted {
            target: started_target,
            session_id: started,
        } => {
            assert_eq!(started_target, target);
            assert_eq!(started, session_id);
        }
        other => panic!("expected LogcatStarted, got {other:?}"),
    }
}

#[tokio::test]
async fn injected_shell_open_failure_is_reported() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial).await;

    transport.inject_fault(
        FakeOperation::StartShell,
        FakeFault::Fail(BridgeError::new(
            ErrorCode::DeviceUnavailable,
            "fake.start_shell_failed",
            "injected shell failure",
        )),
    );
    let session_id = ShellSessionId::new();
    let size = ShellSize::new(80, 24).expect("fixture shell size is valid");
    bridge
        .try_send(BackendCommand::OpenShell {
            target,
            session_id,
            size,
        })
        .expect("queue OpenShell");

    match next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ShellFailed { session_id: failed, .. } if *failed == session_id)
    })
    .await
    {
        BackendEvent::ShellFailed { session_id: failed, error } => {
            assert_eq!(failed, session_id);
            assert_eq!(error.code, ErrorCode::DeviceUnavailable);
            assert_eq!(error.message_key, "fake.start_shell_failed");
        }
        other => panic!("expected ShellFailed, got {other:?}"),
    }
    assert_eq!(transport.opened_shells(), 0);
}

#[tokio::test]
async fn closing_a_shell_while_its_open_is_pending_does_not_announce_it() {
    let transport = Arc::new(FakeAdbTransport::default());
    let mut bridge = start(&transport);
    let serial = serial();
    let _ = initial_snapshot(&mut bridge).await;
    let target = select_and_load(&mut bridge, &serial).await;

    let gate = Arc::new(tokio::sync::Notify::new());
    transport.inject_fault(
        FakeOperation::StartShell,
        FakeFault::Hold(Arc::clone(&gate)),
    );
    let session_id = ShellSessionId::new();
    let size = ShellSize::new(80, 24).expect("fixture shell size is valid");
    bridge
        .try_send(BackendCommand::OpenShell {
            target: target.clone(),
            session_id,
            size,
        })
        .expect("queue OpenShell");
    bridge
        .try_send(BackendCommand::CloseShell(session_id))
        .expect("queue CloseShell");
    // A command queued behind the open/close pair proves the control loop
    // consumed both while the handshake is still held.
    bridge
        .try_send(BackendCommand::LoadProcesses(target.clone()))
        .expect("queue LoadProcesses");
    next_matching(&mut bridge, |event| {
        matches!(event, BackendEvent::ProcessesLoaded(snapshot) if snapshot.target == target)
    })
    .await;

    gate.notify_one();
    let deadline = tokio::time::Instant::now() + QUIET_WINDOW;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, bridge.next_event()).await {
            Ok(Some(BackendEvent::ShellOpened {
                session_id: opened, ..
            })) if opened == session_id => {
                panic!("a shell closed while pending must not be announced as opened");
            }
            Ok(Some(BackendEvent::ShellFailed {
                session_id: failed, ..
            })) if failed == session_id => {
                panic!("a shell closed while pending must not report a failure");
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("backend event channel closed unexpectedly"),
            Err(_) => break,
        }
    }
}
