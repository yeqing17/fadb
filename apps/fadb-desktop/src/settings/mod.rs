//! The in-window settings workspace: a fixed category rail on the left and a
//! scrolling content column on the right. Settings values themselves stay on
//! [`crate::app::FadbApp`]; this module renders them and reports user intent
//! back as [`SettingsAction`]s for the app to apply.

mod changelog;
mod components;
mod navigation;
mod sections;

use eframe::egui;
use fadb_domain::UpdateInfo;

use crate::{
    app::UpdateStatus,
    i18n::{Language, text},
    panels::{
        files::FileSizeUnit,
        screenshot::{CONTINUOUS_COUNT_MAX, CONTINUOUS_MAX_INTERVAL_SECONDS},
    },
};

/// Maximum width of the content column so rows stay readable on wide windows.
const CONTENT_MAX_WIDTH: f32 = 880.0;
/// Below this width a setting's control is stacked under its label.
const STACKED_BELOW_WIDTH: f32 = 620.0;

/// A settings category in the left navigation rail. Only categories that hold
/// real settings are listed; Logcat, mirror and AI settings join once they
/// have user-configurable options.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum SettingsCategory {
    #[default]
    General,
    DeviceAdb,
    Terminal,
    Files,
    Screenshots,
    Changelog,
    About,
}

impl SettingsCategory {
    pub(crate) const ALL: [Self; 7] = [
        Self::General,
        Self::DeviceAdb,
        Self::Terminal,
        Self::Files,
        Self::Screenshots,
        Self::Changelog,
        Self::About,
    ];

    /// i18n key of the category name (navigation label and page title).
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::General => "settings.category.general",
            Self::DeviceAdb => "settings.category.device_adb",
            Self::Terminal => "settings.category.terminal",
            Self::Files => "settings.category.files",
            Self::Screenshots => "settings.category.screenshots",
            Self::Changelog => "settings.category.changelog",
            Self::About => "settings.category.about",
        }
    }

    /// i18n key of the one-line description shown under the page title.
    pub(crate) const fn description_key(self) -> &'static str {
        match self {
            Self::General => "settings.category.general.description",
            Self::DeviceAdb => "settings.category.device_adb.description",
            Self::Terminal => "settings.category.terminal.description",
            Self::Files => "settings.category.files.description",
            Self::Screenshots => "settings.category.screenshots.description",
            Self::Changelog => "settings.category.changelog.description",
            Self::About => "settings.category.about.description",
        }
    }

    /// Emoji shown next to the category name.
    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Self::General => "⚙",
            Self::DeviceAdb => "📱",
            Self::Terminal => "💻",
            Self::Files => "📁",
            Self::Screenshots => "📷",
            Self::Changelog => "📜",
            Self::About => "ℹ",
        }
    }

    /// Whether "restore defaults" has anything to act on in this category.
    /// Device & ADB, Changelog and About only display information.
    pub(crate) const fn has_defaults(self) -> bool {
        !matches!(self, Self::DeviceAdb | Self::Changelog | Self::About)
    }
}

/// Feedback from the screenshot folder's "apply" / "open folder" actions.
pub(crate) enum ScreenshotFeedback {
    Applied,
    Failed(String),
    OpenFailed(String),
    LimitsApplied,
    InvalidCount,
    InvalidInterval,
}

/// UI state owned by the settings workspace while it is open.
#[derive(Default)]
pub(crate) struct SettingsPanelState {
    active: SettingsCategory,
    /// Text in the screenshot folder field while it differs from the saved
    /// value, so an unapplied draft survives category switches.
    screenshot_draft: Option<String>,
    screenshot_feedback: Option<ScreenshotFeedback>,
    /// Continuous-capture drafts; parsed and applied only after validation.
    screenshot_count_draft: Option<String>,
    screenshot_interval_draft: Option<String>,
    screenshot_limits_feedback: Option<ScreenshotFeedback>,
    /// A count above the no-confirmation limit waiting for the explicit
    /// second confirmation; `(count, interval_seconds)`.
    screenshot_pending_limits: Option<(u32, u64)>,
    /// The category whose "restore defaults" is waiting for confirmation.
    confirm_reset: Option<SettingsCategory>,
}

impl SettingsPanelState {
    /// Validates `draft`, and only on success replaces the saved folder value
    /// (trimmed) with it. The previous value stays untouched on failure and
    /// the error detail is kept for display.
    pub(crate) fn apply_screenshot_draft(&mut self, draft: &str, applied: &mut String) -> bool {
        match validate_screenshot_directory(draft) {
            Ok(_) => {
                draft.trim().clone_into(applied);
                self.screenshot_draft = None;
                self.screenshot_feedback = Some(ScreenshotFeedback::Applied);
                true
            }
            Err(detail) => {
                self.screenshot_feedback = Some(ScreenshotFeedback::Failed(detail));
                false
            }
        }
    }

    /// Validates and applies the continuous-capture fields. A count above the
    /// safe limit is parked for the page's explicit second confirmation step
    /// instead of being written; anything invalid keeps the saved values.
    /// Returns whether the values were applied immediately.
    pub(crate) fn apply_continuous_capture_draft(
        &mut self,
        count: u32,
        interval_seconds: u64,
        applied_count: &mut u32,
        applied_interval_seconds: &mut u64,
    ) -> bool {
        if count > crate::panels::screenshot::CONTINUOUS_COUNT_LIMIT {
            self.screenshot_pending_limits = Some((count, interval_seconds));
            self.screenshot_limits_feedback = None;
            false
        } else {
            *applied_count = count;
            *applied_interval_seconds = interval_seconds;
            self.screenshot_pending_limits = None;
            self.screenshot_count_draft = None;
            self.screenshot_interval_draft = None;
            self.screenshot_limits_feedback = Some(ScreenshotFeedback::LimitsApplied);
            true
        }
    }

    /// Applies the continuous-capture values that were parked because the
    /// count exceeded the no-confirmation limit.
    pub(crate) fn confirm_pending_continuous_capture(
        &mut self,
        applied_count: &mut u32,
        applied_interval_seconds: &mut u64,
    ) {
        if let Some((count, interval_seconds)) = self.screenshot_pending_limits.take() {
            *applied_count = count;
            *applied_interval_seconds = interval_seconds;
            self.screenshot_count_draft = None;
            self.screenshot_interval_draft = None;
            self.screenshot_limits_feedback = Some(ScreenshotFeedback::LimitsApplied);
        }
    }
}

/// Parses the continuous-capture fields, returning a user-facing validation
/// failure that leaves the previously saved settings untouched.
pub(crate) fn parse_continuous_capture(
    count: &str,
    interval_seconds: &str,
) -> Result<(u32, u64), ScreenshotFeedback> {
    let count = count
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|count| (1..=CONTINUOUS_COUNT_MAX).contains(count))
        .ok_or(ScreenshotFeedback::InvalidCount)?;
    let interval_seconds = interval_seconds
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|seconds| (1..=CONTINUOUS_MAX_INTERVAL_SECONDS).contains(seconds))
        .ok_or(ScreenshotFeedback::InvalidInterval)?;
    Ok((count, interval_seconds))
}

/// The app-owned values the settings pages read and write.
pub(crate) struct SettingsView<'a> {
    pub(crate) language: &'a mut Language,
    pub(crate) dark_mode: &'a mut bool,
    pub(crate) terminal_auto_connect: &'a mut bool,
    pub(crate) file_size_unit: &'a mut FileSizeUnit,
    pub(crate) screenshot_directory: &'a mut String,
    pub(crate) screenshot_auto_capture: &'a mut bool,
    pub(crate) screenshot_continuous_count: &'a mut u32,
    pub(crate) screenshot_continuous_interval_seconds: &'a mut u64,
    pub(crate) adb_path: Option<&'a str>,
    pub(crate) diagnostics_open: &'a mut bool,
    pub(crate) update_status: &'a UpdateStatus,
    pub(crate) auto_check: &'a mut bool,
}

/// An operation requested by a settings page, applied by the app after the
/// frame is laid out (so the pages never need mutable access to the app).
pub(crate) enum SettingsAction {
    Close,
    CheckForUpdates,
    DownloadUpdate(UpdateInfo),
    CancelUpdateDownload(UpdateInfo),
    RestartToUpdate,
}

/// Shows the settings workspace (equivalent of the old settings window).
pub(crate) fn show(
    context: &egui::Context,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    let language = *view.language;
    navigation::show(context, state, language);
    if state
        .confirm_reset
        .is_some_and(|pending| pending != state.active)
    {
        state.confirm_reset = None;
    }
    footer(context, state, view, language);

    let mut actions = Vec::new();
    let palette = crate::theme::palette(context.theme() == egui::Theme::Dark);
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(palette.central_fill)
                .inner_margin(egui::Margin::same(14)),
        )
        .show(context, |ui| {
            let category = state.active;
            if header(ui, language, category) {
                actions.push(SettingsAction::Close);
            }
            ui.add_space(10.0);
            egui::ScrollArea::vertical()
                .id_salt(("settings-scroll", category.key()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(CONTENT_MAX_WIDTH));
                    let mut page_actions = match category {
                        SettingsCategory::General => sections::general::show(ui, language, view),
                        SettingsCategory::DeviceAdb => {
                            sections::device_adb::show(ui, language, view)
                        }
                        SettingsCategory::Terminal => sections::terminal::show(ui, language, view),
                        SettingsCategory::Files => sections::files::show(ui, language, view),
                        SettingsCategory::Screenshots => {
                            sections::screenshots::show(ui, language, state, view)
                        }
                        SettingsCategory::Changelog => sections::changelog::show(ui, language),
                        SettingsCategory::About => sections::about::show(ui, language),
                    };
                    actions.append(&mut page_actions);
                });
        });
    actions
}

/// Page heading: icon tile, category title, one-line description and a way
/// back to the main workspace. Returns true when "back" was clicked.
fn header(ui: &mut egui::Ui, language: Language, category: SettingsCategory) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        let dark = ui.visuals().dark_mode;
        let palette = crate::theme::palette(dark);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(10), crate::theme::ACCENT);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            category.icon(),
            egui::FontId::proportional(20.0),
            palette.on_accent,
        );
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(text(language, category.key()))
                    .size(20.0)
                    .strong(),
            );
            ui.label(
                egui::RichText::new(text(language, category.description_key()))
                    .size(12.5)
                    .weak(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(text(language, "settings.back_to_app")).clicked() {
                close = true;
            }
        });
    });
    close
}

/// Bottom bar: auto-save hint on the left, restore-defaults on the right with
/// a two-step confirmation.
fn footer(
    context: &egui::Context,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
    language: Language,
) {
    egui::TopBottomPanel::bottom("settings-footer").show(context, |ui| {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(text(language, "settings.footer.hint"))
                    .small()
                    .weak(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let category = state.active;
                if state.confirm_reset == Some(category) {
                    if ui
                        .button(text(language, "settings.reset_confirm_action"))
                        .clicked()
                    {
                        restore_category_defaults(category, view, context);
                        state.screenshot_draft = None;
                        state.screenshot_feedback = None;
                        state.screenshot_count_draft = None;
                        state.screenshot_interval_draft = None;
                        state.screenshot_limits_feedback = None;
                        state.screenshot_pending_limits = None;
                        state.confirm_reset = None;
                    }
                    if ui.button(text(language, "cancel")).clicked() {
                        state.confirm_reset = None;
                    }
                    ui.label(text(language, "settings.reset_confirm"));
                } else if category.has_defaults()
                    && ui.button(text(language, "settings.reset")).clicked()
                {
                    state.confirm_reset = Some(category);
                }
            });
        });
        ui.add_space(8.0);
    });
}

/// Resets only the settings shown on the current category page. Unrelated
/// data (device history, AI credentials, quick commands) is never touched.
fn restore_category_defaults(
    category: SettingsCategory,
    view: &mut SettingsView<'_>,
    context: &egui::Context,
) {
    match category {
        SettingsCategory::General => {
            *view.dark_mode = true;
            *view.language = Language::Chinese;
            *view.auto_check = true;
            context.set_theme(egui::ThemePreference::Dark);
        }
        SettingsCategory::Terminal => *view.terminal_auto_connect = true,
        SettingsCategory::Files => *view.file_size_unit = FileSizeUnit::default(),
        SettingsCategory::Screenshots => {
            *view.screenshot_directory = String::new();
            *view.screenshot_auto_capture = true;
            *view.screenshot_continuous_count = crate::panels::screenshot::CONTINUOUS_DEFAULT_COUNT;
            *view.screenshot_continuous_interval_seconds =
                crate::panels::screenshot::CONTINUOUS_DEFAULT_INTERVAL_SECONDS;
        }
        SettingsCategory::DeviceAdb | SettingsCategory::Changelog | SettingsCategory::About => {}
    }
}

/// Resolves the persisted screenshot directory setting. An empty (or blank)
/// value keeps the historical `<working directory>/screenshots` default.
pub(crate) fn resolve_screenshot_directory(configured: &str) -> std::path::PathBuf {
    let configured = configured.trim();
    if configured.is_empty() {
        std::env::current_dir()
            .unwrap_or_default()
            .join("screenshots")
    } else {
        std::path::PathBuf::from(configured)
    }
}

/// Checks that the screenshot folder can actually be used before it replaces
/// a working setting: the directory must exist (or be creatable) and be a
/// directory. Returns a human-readable reason on failure.
pub(crate) fn validate_screenshot_directory(
    configured: &str,
) -> Result<std::path::PathBuf, String> {
    let directory = resolve_screenshot_directory(configured);
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("{} ({error})", directory.display()))?;
    if directory.is_dir() {
        Ok(directory)
    } else {
        Err(format!("{} is not a directory", directory.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("fadb-settings-{name}-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn applying_a_valid_screenshot_directory_trims_and_updates() {
        let directory = temp_path("valid");
        let mut state = SettingsPanelState::default();
        let mut applied = String::from("previous");
        let draft = format!("  {}  ", directory.display());
        assert!(state.apply_screenshot_draft(&draft, &mut applied));
        assert_eq!(applied, directory.display().to_string());
        assert!(directory.is_dir());
        assert!(state.screenshot_draft.is_none());
        assert!(matches!(
            state.screenshot_feedback,
            Some(ScreenshotFeedback::Applied)
        ));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn applying_a_file_as_screenshot_directory_keeps_the_previous_value() {
        let file = temp_path("file.txt");
        std::fs::write(&file, b"not a folder").expect("temp file is writable");
        let mut state = SettingsPanelState::default();
        let mut applied = String::from("previous");
        let accepted = state.apply_screenshot_draft(&file.display().to_string(), &mut applied);
        assert!(!accepted);
        assert_eq!(applied, "previous");
        assert!(matches!(
            state.screenshot_feedback,
            Some(ScreenshotFeedback::Failed(_))
        ));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn only_information_categories_skip_restore_defaults() {
        assert!(SettingsCategory::General.has_defaults());
        assert!(SettingsCategory::Terminal.has_defaults());
        assert!(SettingsCategory::Files.has_defaults());
        assert!(SettingsCategory::Screenshots.has_defaults());
        assert!(!SettingsCategory::DeviceAdb.has_defaults());
        assert!(!SettingsCategory::Changelog.has_defaults());
        assert!(!SettingsCategory::About.has_defaults());
    }

    #[test]
    fn continuous_capture_parsing_enforces_and_reports_the_limits() {
        assert!(matches!(parse_continuous_capture("10", "2"), Ok((10, 2))));
        assert!(matches!(
            parse_continuous_capture("0", "2"),
            Err(ScreenshotFeedback::InvalidCount)
        ));
        assert!(matches!(
            parse_continuous_capture("1001", "2"),
            Err(ScreenshotFeedback::InvalidCount)
        ));
        assert!(matches!(
            parse_continuous_capture("abc", "2"),
            Err(ScreenshotFeedback::InvalidCount)
        ));
        assert!(matches!(
            parse_continuous_capture("10", "0"),
            Err(ScreenshotFeedback::InvalidInterval)
        ));
        assert!(matches!(
            parse_continuous_capture("10", "3601"),
            Err(ScreenshotFeedback::InvalidInterval)
        ));
        assert!(matches!(
            parse_continuous_capture("10", "1.5"),
            Err(ScreenshotFeedback::InvalidInterval)
        ));
    }

    #[test]
    fn more_than_one_hundred_shots_needs_confirmation_before_applying() {
        let mut state = SettingsPanelState::default();
        let mut count = 10;
        let mut interval = 2;
        assert!(state.apply_continuous_capture_draft(100, 3, &mut count, &mut interval));
        assert_eq!((count, interval), (100, 3));
        assert!(state.screenshot_pending_limits.is_none());
        assert!(matches!(
            state.screenshot_limits_feedback,
            Some(ScreenshotFeedback::LimitsApplied)
        ));

        let mut pending_state = SettingsPanelState::default();
        assert!(
            !pending_state.apply_continuous_capture_draft(150, 5, &mut count, &mut interval,),
            "above the safe limit the draft must wait for confirmation"
        );
        assert_eq!(
            (count, interval),
            (100, 3),
            "the working values stay untouched while waiting"
        );
        assert_eq!(pending_state.screenshot_pending_limits, Some((150, 5)));
        pending_state.confirm_pending_continuous_capture(&mut count, &mut interval);
        assert_eq!((count, interval), (150, 5));
        assert!(pending_state.screenshot_pending_limits.is_none());
        assert!(matches!(
            pending_state.screenshot_limits_feedback,
            Some(ScreenshotFeedback::LimitsApplied)
        ));
    }
}
