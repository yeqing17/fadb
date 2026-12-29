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
const UPDATE_STARTUP_DELAY: Duration = Duration::from_secs(5);
/// While the app stays open, automatic checks run once per hour.
const UPDATE_AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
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
    /// Whether periodic automatic checks are enabled (persisted).
    pub(super) auto_check: bool,
    /// Unix seconds of the last *successful* check (persisted); failures
    /// never update it.
    pub(super) last_check_epoch: Option<i64>,
    /// When the next automatic check is due. The first slot is five seconds
    /// after launch; after each run the slot advances by one hour. `None`
    /// until the first update frame computes it, or after the option is
    /// disabled. Cleared on disable so re-enabling checks again promptly.
    pub(super) next_auto_check: Option<Instant>,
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
            next_auto_check: None,
        }
    }

    /// Whether a newer release is known and waiting for the user's action.
    /// Drives the indicator on the settings gear in the top bar.
    pub(super) fn has_available_update(&self) -> bool {
        matches!(
            self.status,
            UpdateStatus::Available(_)
                | UpdateStatus::Downloading { .. }
                | UpdateStatus::Downloaded
        )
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
                    // Only a successful round-trip refreshes the persisted
                    // last-check timestamp; failures retry at the next hourly
                    // automatic slot (or on a manual check).
                    self.update_state.last_check_epoch = Some(now_epoch_secs());
                    self.update_state.status = match outcome {
                        UpdateCheckOutcome::UpToDate => UpdateStatus::UpToDate,
                        UpdateCheckOutcome::Available(info) => {
                            // The settings window may be closed (an automatic
                            // check), so toast as well.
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

    /// Drive the automatic update schedule: the first check runs five seconds
    /// after launch, then once every hour while the option stays enabled.
    /// The schedule is independent of the persisted last-check timestamp.
    pub(super) fn maybe_auto_check_update(&mut self, context: &egui::Context) {
        let now = Instant::now();
        match plan_auto_check(
            self.update_state.auto_check,
            &mut self.update_state.next_auto_check,
            now,
            self.launched_at,
        ) {
            AutoCheckPlan::Disabled => {}
            AutoCheckPlan::Wait(delay) => context.request_repaint_after(delay),
            AutoCheckPlan::CheckNow { next_delay } => {
                // Never stack an automatic check on top of one that is still
                // running (or refresh an offer the user has not acted on):
                // the slot has already advanced, only the wake-up is needed.
                if !matches!(self.update_state.status, UpdateStatus::Checking)
                    && !self.update_state.has_available_update()
                {
                    self.update_state.status = UpdateStatus::Checking;
                    self.send(BackendCommand::CheckForUpdates);
                }
                // egui does not repaint an idle window, so schedule the
                // wake-up for the following hourly slot as well.
                context.request_repaint_after(next_delay);
            }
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

#[derive(Debug, PartialEq, Eq)]
enum AutoCheckPlan {
    Disabled,
    Wait(Duration),
    CheckNow { next_delay: Duration },
}

/// Plans the next automatic check slot. `next_check` persists across frames;
/// the first call arms it at five seconds after launch. Every due slot moves
/// it forward by one hour so an automatic check can never fire in a loop.
fn plan_auto_check(
    auto_check: bool,
    next_check: &mut Option<Instant>,
    now: Instant,
    launched_at: Instant,
) -> AutoCheckPlan {
    if !auto_check {
        *next_check = None;
        return AutoCheckPlan::Disabled;
    }
    let due = *next_check.get_or_insert(launched_at + UPDATE_STARTUP_DELAY);
    if now >= due {
        *next_check = Some(now + UPDATE_AUTO_CHECK_INTERVAL);
        AutoCheckPlan::CheckNow {
            next_delay: UPDATE_AUTO_CHECK_INTERVAL,
        }
    } else {
        AutoCheckPlan::Wait(due - now)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn available_info() -> UpdateInfo {
        UpdateInfo {
            version: "9.9.0".to_owned(),
            url: "https://example.invalid/release".to_owned(),
            asset_url: None,
            asset_size: None,
            checksum_url: None,
            mirrors: Vec::new(),
        }
    }

    #[test]
    fn automatic_check_starts_after_delay_and_then_runs_hourly() {
        let launched_at = Instant::now();
        let mut next = None;
        assert_eq!(
            plan_auto_check(true, &mut next, launched_at, launched_at),
            AutoCheckPlan::Wait(UPDATE_STARTUP_DELAY)
        );
        assert_eq!(next, Some(launched_at + UPDATE_STARTUP_DELAY));

        let before_first =
            launched_at + UPDATE_STARTUP_DELAY.saturating_sub(Duration::from_millis(1));
        assert_eq!(
            plan_auto_check(true, &mut next, before_first, launched_at),
            AutoCheckPlan::Wait(Duration::from_millis(1))
        );

        let first_fire = launched_at + UPDATE_STARTUP_DELAY;
        assert_eq!(
            plan_auto_check(true, &mut next, first_fire, launched_at),
            AutoCheckPlan::CheckNow {
                next_delay: UPDATE_AUTO_CHECK_INTERVAL
            }
        );
        assert_eq!(next, Some(first_fire + UPDATE_AUTO_CHECK_INTERVAL));

        let mid_interval = first_fire + Duration::from_secs(60 * 59);
        assert_eq!(
            plan_auto_check(true, &mut next, mid_interval, launched_at),
            AutoCheckPlan::Wait(Duration::from_secs(60))
        );

        let second_fire = first_fire + UPDATE_AUTO_CHECK_INTERVAL;
        assert_eq!(
            plan_auto_check(true, &mut next, second_fire, launched_at),
            AutoCheckPlan::CheckNow {
                next_delay: UPDATE_AUTO_CHECK_INTERVAL
            }
        );
        assert_eq!(next, Some(second_fire + UPDATE_AUTO_CHECK_INTERVAL));
    }

    #[test]
    fn disabled_automatic_check_clears_its_slot() {
        let launched_at = Instant::now();
        let mut next = Some(launched_at + UPDATE_STARTUP_DELAY);
        assert_eq!(
            plan_auto_check(false, &mut next, launched_at, launched_at),
            AutoCheckPlan::Disabled
        );
        assert_eq!(next, None);

        // Re-enabling later checks immediately instead of waiting for a
        // stale slot, then resumes the hourly cadence.
        let reenabled_at = launched_at + Duration::from_secs(60 * 10);
        assert_eq!(
            plan_auto_check(true, &mut next, reenabled_at, launched_at),
            AutoCheckPlan::CheckNow {
                next_delay: UPDATE_AUTO_CHECK_INTERVAL
            }
        );
        assert_eq!(next, Some(reenabled_at + UPDATE_AUTO_CHECK_INTERVAL));
    }

    #[test]
    fn available_update_indicator_follows_update_status() {
        let mut state = UpdateState::load(None);
        assert!(!state.has_available_update());
        state.status = UpdateStatus::Checking;
        assert!(!state.has_available_update());
        state.status = UpdateStatus::UpToDate;
        assert!(!state.has_available_update());
        state.status = UpdateStatus::Failed {
            message_key: "update.failed",
            detail: String::new(),
            hint_key: "update.hint",
        };
        assert!(!state.has_available_update());
        state.status = UpdateStatus::Available(available_info());
        assert!(state.has_available_update());
        state.status = UpdateStatus::Downloading {
            info: available_info(),
            received: 1,
            total: Some(2),
        };
        assert!(state.has_available_update());
        state.status = UpdateStatus::Downloaded;
        assert!(state.has_available_update());
    }
}
