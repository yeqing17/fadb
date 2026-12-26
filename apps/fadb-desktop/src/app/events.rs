//! Backend event pump: applies runtime events to the panel and window state and
//! sends follow-up commands through the same runtime bridge.

use fadb_domain::{BackendCommand, BackendEvent, BridgeError, DeviceRecord};

use super::{FadbApp, pending_select_target};

// A flat event switch: verbose but exhaustive over BackendEvent, so a
// new event forces a decision here.
#[allow(clippy::too_many_lines)]
pub(super) fn process_events(app: &mut FadbApp) {
    for event in app.runtime.drain() {
        app.shell.handle_event(&event);
        app.screenshot.handle_event(&app.runtime.context(), &event);
        app.assistant.handle_event(&event);
        let application_commands = app.applications.handle_event(&event);
        for command in application_commands {
            app.send(command);
        }
        app.processes.handle_event(&event);
        app.performance.handle_event(&event);
        let file_commands = app.files.handle_event(app.language, &event);
        for command in file_commands {
            app.send(command);
        }
        app.logcat.handle_event(&event);
        app.layout.handle_event(&event);
        app.webview.handle_event(&event);
        app.wireless.handle_event(&event);
        app.mirror.handle_event(&event);
        match event {
            BackendEvent::AdbReady { path, version } => {
                app.adb_path = Some(path);
                app.adb_version = Some(version);
                app.last_error = None;
            }
            BackendEvent::AdbUnavailable(error) => app.last_error = Some(error),
            BackendEvent::AdbConnecting(endpoint) => {
                app.connecting_endpoint = Some(endpoint);
                app.last_error = None;
            }
            BackendEvent::AdbConnected(endpoint) => {
                app.connecting_endpoint = None;
                app.remember_endpoint(endpoint);
                app.last_error = None;
            }
            BackendEvent::AdbConnectFailed { endpoint, error } => {
                app.connecting_endpoint = None;
                app.pending_select = None;
                app.last_error = Some(BridgeError::new(
                    error.code,
                    error.message_key,
                    format!("{} ({endpoint})", error.detail),
                ));
            }
            event @ (BackendEvent::UpdateChecked(_)
            | BackendEvent::UpdateDownloadProgress { .. }
            | BackendEvent::UpdateDownloadFinished(_)) => app.handle_update_event(event),
            BackendEvent::DevicesChanged(snapshot) => {
                // Drop cached overviews for connections that are gone
                // (unplugged, disconnected, or reconnected with a new
                // generation). Live devices keep theirs, which is what
                // makes switching back feel instant.
                app.overviews.retain(|target, _| {
                    snapshot
                        .devices
                        .iter()
                        .any(|record| record.target() == *target)
                });
                if snapshot.selected != app.snapshot.selected {
                    app.loading_overview = false;
                }
                // A connect the user just asked for selects itself: the
                // first device list that shows the endpoint online claims
                // the selection, no separate 选择 click needed.
                let pending = app
                    .pending_select
                    .as_ref()
                    .map(|(target, born)| (target.as_str(), born.elapsed()));
                if let Some(target) = pending_select_target(pending, &snapshot) {
                    app.pending_select = None;
                    if app.snapshot.selected.as_ref() != Some(target) {
                        let serial = target.clone();
                        app.snapshot = snapshot;
                        app.send(BackendCommand::SelectDevice(Some(serial)));
                        continue;
                    }
                }
                let auto_select = app.auto_select_requested
                    && app.snapshot.selected.is_none()
                    && snapshot.selected.is_none()
                    && snapshot
                        .devices
                        .first()
                        .is_some_and(|record| record.descriptor.state.is_online());
                if auto_select
                    && let Some(serial) = snapshot
                        .devices
                        .first()
                        .map(|record| &record.descriptor.serial)
                {
                    // The next DevicesChanged carries the selection; the
                    // clone below keeps this event's state intact.
                    let serial = serial.clone();
                    app.snapshot = snapshot;
                    app.send(BackendCommand::SelectDevice(Some(serial)));
                    app.auto_select_requested = false;
                    continue;
                }
                let previous_target = app.selected_record().map(DeviceRecord::target);
                app.snapshot = snapshot;
                let target = app.selected_record().map(DeviceRecord::target);
                app.applications.reset_for(target.clone());
                app.processes.reset_for(target.clone());
                app.performance.reset_for(target.clone());
                app.layout.reset_for(target.clone());
                app.webview.reset_for(target.clone());
                for command in app.logcat.reset_for(target.clone()) {
                    app.send(command);
                }
                // The background poll delivers an unchanged snapshot
                // every few seconds; resetting these gates on every event
                // would drag the performance sampler down to the poll
                // cadence. A real switch still reloads immediately.
                if target != previous_target {
                    app.last_process_refresh = None;
                    app.last_performance_refresh = None;
                    app.last_application_load = None;
                }
            }
            BackendEvent::OverviewLoading(target) => {
                app.loading_overview =
                    app.selected_record().map(DeviceRecord::target).as_ref() == Some(&target);
            }
            BackendEvent::OverviewLoaded { target, overview } => {
                let selected_target = app.selected_record().map(DeviceRecord::target);
                if selected_target.as_ref() == Some(&target) {
                    app.loading_overview = false;
                    app.last_error = None;
                }
                // A result for a connection that disappeared while the
                // task was running is not worth caching.
                if app
                    .snapshot
                    .devices
                    .iter()
                    .any(|record| record.target() == target)
                {
                    app.overviews.insert(target, *overview);
                }
            }
            BackendEvent::OverviewFailed { target, error } => {
                if app.selected_record().map(DeviceRecord::target).as_ref() == Some(&target) {
                    app.loading_overview = false;
                    app.last_error = Some(error);
                }
            }
            BackendEvent::ProcessesFailed { target, error }
            | BackendEvent::PerformanceFailed { target, error }
            | BackendEvent::ApplicationsFailed { target, error }
            | BackendEvent::ApplicationDetailsFailed { target, error, .. }
            | BackendEvent::ApplicationActionFailed { target, error, .. }
            | BackendEvent::ApkInstallFailed { target, error, .. }
            | BackendEvent::MirrorFailed { target, error, .. }
            | BackendEvent::MirrorRecordingFailed { target, error } => {
                // A failure from an old or non-selected connection must
                // not surface against the device currently shown.
                if app.selected_record().map(DeviceRecord::target).as_ref() == Some(&target) {
                    app.last_error = Some(error);
                }
            }
            BackendEvent::OperationFailed(error) => {
                app.loading_overview = false;
                app.last_error = Some(error);
            }
            BackendEvent::ApplicationsLoaded(_) => {
                // Dev hook: mirror a first-row click so panel screenshots
                // include the details pane without scripted input.
                if app.auto_select_app
                    && let Some(target) = app.applications.target.clone()
                    && let Some(package) = app
                        .applications
                        .applications
                        .first()
                        .map(|app| app.package.clone())
                {
                    app.auto_select_app = false;
                    app.applications.selected = Some(package.clone());
                    app.send(BackendCommand::LoadApplicationDetails {
                        request_id: fadb_domain::OperationId::new(),
                        target,
                        package,
                    });
                }
            }
            BackendEvent::ShellOpened { .. }
            | BackendEvent::ShellOutput { .. }
            | BackendEvent::ShellClosed { .. }
            | BackendEvent::ShellFailed { .. }
            | BackendEvent::ProcessesLoading(_)
            | BackendEvent::ProcessesLoaded(_)
            | BackendEvent::PerformanceLoading(_)
            | BackendEvent::PerformanceLoaded(_)
            | BackendEvent::ApplicationsLoading(_)
            | BackendEvent::ApplicationDetailsLoading { .. }
            | BackendEvent::ApplicationDetailsLoaded { .. }
            | BackendEvent::ApplicationActionStarted { .. }
            | BackendEvent::ApplicationActionCompleted { .. }
            | BackendEvent::ApplicationMetadataLoaded { .. }
            | BackendEvent::ApkInstallLoading { .. }
            | BackendEvent::ApkInstallFinished { .. }
            | BackendEvent::PairFinished { .. }
            | BackendEvent::PairFailed { .. }
            | BackendEvent::TcpIpEnabled { .. }
            | BackendEvent::TcpIpFailed { .. }
            | BackendEvent::MdnsServicesLoaded { .. }
            | BackendEvent::MdnsFailed { .. }
            | BackendEvent::MirrorStarted { .. }
            | BackendEvent::MirrorStopped { .. }
            | BackendEvent::MirrorRecordingSaved { .. }
            | BackendEvent::ScreenshotLoading { .. }
            | BackendEvent::ScreenshotCaptured { .. }
            | BackendEvent::ScreenshotFailed { .. }
            | BackendEvent::AiReady { .. }
            | BackendEvent::AiUnavailable { .. }
            | BackendEvent::AiChatCompleted { .. }
            | BackendEvent::AiChatFailed { .. }
            | BackendEvent::DirectoryLoading { .. }
            | BackendEvent::DirectoryLoaded { .. }
            | BackendEvent::DirectoryFailed { .. }
            | BackendEvent::FileTransferStarted { .. }
            | BackendEvent::FileTransferProgress { .. }
            | BackendEvent::FileTransferCompleted { .. }
            | BackendEvent::FileTransferFailed { .. }
            | BackendEvent::FileTransferCancelled { .. }
            | BackendEvent::FileMutationStarted { .. }
            | BackendEvent::FileMutationCompleted { .. }
            | BackendEvent::FileMutationFailed { .. }
            | BackendEvent::LogcatStarted { .. }
            | BackendEvent::LogcatOutput { .. }
            | BackendEvent::LogcatClosed { .. }
            | BackendEvent::LogcatFailed { .. }
            | BackendEvent::LayoutLoading { .. }
            | BackendEvent::LayoutCaptured { .. }
            | BackendEvent::LayoutFailed { .. }
            | BackendEvent::WebviewSocketsLoading { .. }
            | BackendEvent::WebviewSocketsLoaded { .. }
            | BackendEvent::WebviewPagesLoading { .. }
            | BackendEvent::WebviewPagesLoaded { .. }
            | BackendEvent::WebviewFailed { .. } => {}
        }
    }
}
