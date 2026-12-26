//! Update-check UI state, settings actions and staged-install glue.
//!
//! The desktop window only owns the presentation state of an update. The
//! network calls, verification and staging live in `runtime::update`; keeping
//! the event and action handlers here makes the update flow readable without
//! scrolling through the whole event loop in `app.rs`.

use std::time::{Duration, Instant};

use eframe::egui;
use fadb_domain::{BackendCommand, BackendEvent, UpdateCheckOutcome, UpdateInfo};

use super::{FadbApp, Toast};
use crate::i18n::text;
use crate::runtime::staged_update_path;

const UPDATE_CHECK_STORAGE_KEY: &str = "fadb.update_check";
const UPDATE_AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const UPDATE_STARTUP_DELAY: Duration = Duration::from_secs(5);
/// Update hints linger longer than ordinary toasts: the check may have run
/// before the user ever opened the settings window.
const UPDATE_TOAST_LIFETIME: Duration = Duration::from_millis(4000);

/// Lifecycle of the update check and download shown in the settings window
/// (and toasted when a check that ran unnoticed at startup finds something).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum UpdateStatus {
    /// No check has run yet this launch.
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    /// A verified binary is streaming to disk. `total` stays `None` when the
    /// server did not advertise a content length (the bar then animates).
    Downloading {
        info: UpdateInfo,
        received: u64,
        total: Option<u64>,
    },
    /// Verified and staged next to the running exe, waiting for the
    /// user-picked restart moment.
    Downloaded,
    Failed {
        message_key: &'static str,
        detail: String,
        hint_key: &'static str,
    },
}

/// Update-check UI state plus the persisted preferences.
#[derive(Debug)]
pub(super) struct UpdateState {
    pub(super) status: UpdateStatus,
    /// Whether the automatic startup check is enabled (persisted).
    pub(super) auto_check: bool,
    /// Unix seconds of the last *successful* check (persisted); failures
    /// never update it so a temporarily offline machine retries next launch.
    pub(super) last_check_epoch: Option<i64>,
    /// The startup gate fires at most once per launch.
    pub(super) startup_check_sent: bool,
}

impl UpdateState {
    pub(super) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let prefs = storage
            .and_then(|storage| storage.get_string(UPDATE_CHECK_STORAGE_KEY))
            .and_then(|stored| serde_json::from_str::<UpdatePrefs>(&stored).ok());
        Self {
            status: UpdateStatus::Idle,
            auto_check: prefs.as_ref().is_none_or(|prefs| prefs.auto_check),
            last_check_epoch: prefs.as_ref().and_then(|prefs| prefs.last_check_epoch),
            startup_check_sent: false,
        }
    }
}

/// The part of [`UpdateState`] that round-trips through local storage.
#[derive(serde::Deserialize, serde::Serialize)]
struct UpdatePrefs {
    auto_check: bool,
    last_check_epoch: Option<i64>,
}

impl FadbApp {
    /// Applies a backend update event. Callers route the three update event
    /// variants here from the main event loop.
    pub(super) fn handle_update_event(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::UpdateChecked(result) => match result {
                Ok(outcome) => {
                    // Only a successful round-trip refreshes the throttle
                    // timestamp; failures retry on the next launch.
                    self.update_state.last_check_epoch = Some(now_epoch_secs());
                    self.update_state.status = match outcome {
                        UpdateCheckOutcome::UpToDate => UpdateStatus::UpToDate,
                        UpdateCheckOutcome::Available(info) => {
                            // The settings window may be closed (the
                            // startup check), so toast as well.
                            self.toast = Some(Toast {
                                text: format!(
                                    "{} v{}",
                                    text(self.language, "update.available"),
                                    info.version
                                ),
                                born: Instant::now(),
                                lifetime: UPDATE_TOAST_LIFETIME,
                            });
                            UpdateStatus::Available(info)
                        }
                    };
                }
                Err(error) => {
                    self.update_state.status = UpdateStatus::Failed {
                        message_key: "update.check_failed",
                        detail: error.detail,
                        hint_key: "update.check_failed_hint",
                    };
                }
            },
            BackendEvent::UpdateDownloadProgress { received, total } => {
                // Progress for an attempt the UI already gave up on
                // (cancelled) lands here and is dropped by the guard.
                if let UpdateStatus::Downloading {
                    received: seen,
                    total: seen_total,
                    ..
                } = &mut self.update_state.status
                {
                    *seen = received;
                    if total.is_some() {
                        *seen_total = total;
                    }
                }
            }
            BackendEvent::UpdateDownloadFinished(Err(error))
                if error.message_key == "update.cancelled" => {}
            BackendEvent::UpdateDownloadFinished(result) => {
                // A cancel puts the status back to Available before the
                // backend's acknowledgement arrives, so only still-downloading
                // states accept the outcome.
                if matches!(self.update_state.status, UpdateStatus::Downloading { .. }) {
                    match result {
                        Ok(()) => self.update_state.status = UpdateStatus::Downloaded,
                        Err(error) => {
                            self.update_state.status = UpdateStatus::Failed {
                                message_key: "update.download_failed",
                                detail: error.detail,
                                hint_key: "update.download_failed_hint",
                            };
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Fire the once-per-launch automatic update check: a few seconds after
    /// startup, only when enabled and the last successful check is stale.
    pub(super) fn maybe_auto_check_update(&mut self) {
        let stale = self.update_state.last_check_epoch.is_none_or(|secs| {
            now_epoch_secs() - secs
                >= i64::try_from(UPDATE_AUTO_CHECK_INTERVAL.as_secs()).unwrap_or(i64::MAX)
        });
        if self.update_state.auto_check
            && !self.update_state.startup_check_sent
            && self.launched_at.elapsed() >= UPDATE_STARTUP_DELAY
            && stale
        {
            self.update_state.startup_check_sent = true;
            self.update_state.status = UpdateStatus::Checking;
            self.send(BackendCommand::CheckForUpdates);
        }
    }

    /// A manual check always fires and shows the checking state at once.
    pub(super) fn check_for_updates_now(&mut self) {
        self.update_state.status = UpdateStatus::Checking;
        self.send(BackendCommand::CheckForUpdates);
    }

    /// Starts a download of an advertised release and shows its progress.
    pub(super) fn start_update_download(&mut self, info: UpdateInfo) {
        self.update_state.status = UpdateStatus::Downloading {
            total: info.asset_size,
            info: info.clone(),
            received: 0,
        };
        self.send(BackendCommand::DownloadUpdate(info));
    }

    /// Drops the in-flight download state back to the advertised release; the
    /// backend acknowledgement for the cancelled attempt is ignored later.
    pub(super) fn cancel_update_download(&mut self, info: UpdateInfo) {
        self.update_state.status = UpdateStatus::Available(info);
        self.send(BackendCommand::CancelUpdateDownload);
    }

    /// Swaps in the staged executable and restarts. On success the updated
    /// process is already running, so this window closes through the normal
    /// exit path and the backend releases its shells and port forwards.
    pub(super) fn restart_to_update(&mut self, context: &egui::Context) {
        match apply_pending_update() {
            Ok(()) => {
                self.runtime.shutdown();
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(detail) => {
                self.update_state.status = UpdateStatus::Failed {
                    message_key: "update.download_failed",
                    detail,
                    hint_key: "update.download_failed_hint",
                };
            }
        }
    }

    /// Persists the update preferences alongside the other app settings.
    pub(super) fn save_update_prefs(&self, storage: &mut dyn eframe::Storage) {
        if let Ok(serialized) = serde_json::to_string(&UpdatePrefs {
            auto_check: self.update_state.auto_check,
            last_check_epoch: self.update_state.last_check_epoch,
        }) {
            storage.set_string(UPDATE_CHECK_STORAGE_KEY, serialized);
        }
    }
}

fn apply_pending_update() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let staged = staged_update_path(&exe);
    if !staged.exists() {
        return Err("the staged update is gone".to_owned());
    }
    let backup = exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(&exe, &backup)
        .map_err(|error| format!("cannot move the running exe aside: {error}"))?;
    if let Err(error) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::rename(&backup, &exe);
        return Err(format!("cannot put the update in place: {error}"));
    }
    match std::process::Command::new(&exe).spawn() {
        Ok(_) => Ok(()),
        Err(error) => {
            // Put the old binary back; the staged one stays for another try.
            let _ = std::fs::rename(&exe, &staged);
            let _ = std::fs::rename(&backup, &exe);
            Err(format!("cannot launch the updated exe: {error}"))
        }
    }
}

/// Current Unix time in seconds, timestamping successful update checks.
fn now_epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .unwrap_or(0)
}
