//! Backend failure diagnostics: reduce failed backend events to the fields
//! that are safe to log and write one warning line per failure.

use fadb_domain::{BackendEvent, BridgeError, DeviceTarget};
use tracing::warn;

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
pub(super) fn log_failure(event: &BackendEvent) {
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
