//! Device discovery, connection lifecycle, and overview loading for the backend.
//!
//! The control loop owns every registry mutation; the helpers in this module
//! spawn background tasks for slow adb round-trips and deliver their raw
//! outcomes back through channels, so a sluggish device never stalls other
//! commands, polling, or shell input.

use std::{path::PathBuf, sync::Arc};

use eframe::egui;
use fadb_adb::{AdbLocator, AdbTransport, ProcessAdbTransport};
use fadb_device::DeviceRegistry;
use fadb_domain::{
    AdbEndpoint, BackendEvent, BridgeError, DeviceDescriptor, DeviceSerial, DeviceTarget,
    ErrorCode, OperationId,
};
use fadb_test_support::FakeAdbTransport;
use tokio::sync::mpsc;
use tracing::{info, warn};

use super::{fake_backend_enabled, send_event};
/// Pairs with a wireless-debugging device; the success event only confirms
/// the pairing, connecting still goes through the regular connect flow.
pub(super) async fn pair_device(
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

pub(super) async fn enable_tcpip(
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

pub(super) async fn list_mdns_services(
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

pub(super) async fn initialize_transport(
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EndpointAction {
    Connect,
    Disconnect,
}

/// Outcome of a background endpoint connect/disconnect, including the device
/// listing taken right after a successful change so the control loop can
/// reconcile the registry without awaiting `adb` itself.
pub(super) struct EndpointOutcome {
    pub(super) action: EndpointAction,
    pub(super) endpoint: AdbEndpoint,
    pub(super) result: Result<(), BridgeError>,
    pub(super) refresh: Option<Result<Vec<DeviceDescriptor>, BridgeError>>,
}

/// Runs an endpoint change and the follow-up device listing on a background
/// task. `adb connect` / `adb disconnect` may take seconds, so the control
/// loop must stay free while they run.
pub(super) fn spawn_endpoint_command(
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

pub(super) struct DeviceListing {
    pub(super) outcome: Result<Vec<DeviceDescriptor>, BridgeError>,
    pub(super) report_errors: bool,
}

/// Asks adb for the device list on a background task and delivers the raw
/// outcome back to the control loop, which owns every registry mutation.
pub(super) fn spawn_device_listing(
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

pub(super) async fn refresh_devices(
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

pub(super) async fn apply_device_listing(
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
pub(super) fn publish_online_targets(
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
pub(super) fn spawn_overview_load(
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
