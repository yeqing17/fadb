//! "Screenshots" settings page: the save folder, validated before it replaces
//! the working value, plus browsing the folder and the capture behaviour
//! (automatic screenshot on open, continuous-capture count and interval).

use eframe::egui;

use crate::{
    i18n::{Language, text},
    panels::screenshot::{CONTINUOUS_COUNT_MAX, CONTINUOUS_MAX_INTERVAL_SECONDS},
    settings::{
        ScreenshotFeedback, SettingsAction, SettingsPanelState, SettingsView, components,
        parse_continuous_capture, resolve_screenshot_directory,
    },
};

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    directory_card(ui, language, state, view);

    ui.add_space(10.0);

    capture_behaviour_card(ui, language, state, view);
    Vec::new()
}

fn directory_card(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
) {
    let saved = view.screenshot_directory.clone();
    let mut text_value = state
        .screenshot_draft
        .clone()
        .unwrap_or_else(|| saved.clone());

    components::card(
        ui,
        "📷",
        text(language, "settings.section.screenshots"),
        |ui| {
            components::setting_row(
                ui,
                text(language, "settings.screenshot_directory"),
                Some(text(language, "settings.screenshot_directory_hint")),
                |ui| {
                    let field_width = (ui.available_width() - 268.0).max(140.0);
                    let hint = resolve_screenshot_directory(&text_value)
                        .display()
                        .to_string();
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 36.0),
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut text_value)
                                    .desired_width(field_width)
                                    .margin(egui::Margin::symmetric(10, 6))
                                    .hint_text(hint),
                            );
                            if edit.changed() {
                                state.screenshot_feedback = None;
                            }
                            if components::outline_button(
                                ui,
                                text(language, "settings.screenshot.browse"),
                            )
                            .clicked()
                            {
                                let mut dialog = rfd::FileDialog::new();
                                let start = resolve_screenshot_directory(&text_value);
                                if start.is_dir() {
                                    dialog = dialog.set_directory(&start);
                                }
                                if let Some(folder) = dialog.pick_folder() {
                                    text_value = folder.display().to_string();
                                    state.screenshot_feedback = None;
                                }
                            }
                            let dirty = text_value.trim() != saved.trim();
                            if ui
                                .add_enabled_ui(dirty, |ui| {
                                    components::large_primary_button(
                                        ui,
                                        text(language, "settings.screenshot.apply"),
                                    )
                                })
                                .inner
                                .clicked()
                                && state
                                    .apply_screenshot_draft(&text_value, view.screenshot_directory)
                            {
                                text_value.clone_from(view.screenshot_directory);
                            }
                            if components::outline_button(
                                ui,
                                text(language, "screenshot_open_directory"),
                            )
                            .clicked()
                            {
                                let directory =
                                    resolve_screenshot_directory(view.screenshot_directory);
                                if let Err(error) =
                                    crate::panels::screenshot::open_directory(&directory)
                                {
                                    state.screenshot_feedback =
                                        Some(ScreenshotFeedback::OpenFailed(error.to_string()));
                                }
                            }
                        },
                    );
                    directory_feedback(ui, language, state.screenshot_feedback.as_ref());
                },
            );
        },
    );

    state.screenshot_draft = if text_value.trim() == view.screenshot_directory.trim() {
        None
    } else {
        Some(text_value)
    };
}

fn directory_feedback(
    ui: &mut egui::Ui,
    language: Language,
    feedback: Option<&ScreenshotFeedback>,
) {
    let label = match feedback {
        Some(ScreenshotFeedback::Applied) => {
            egui::RichText::new(text(language, "settings.screenshot.applied"))
                .small()
                .color(ui.visuals().text_color())
        }
        Some(ScreenshotFeedback::Failed(detail)) => egui::RichText::new(format!(
            "{} {detail}",
            text(language, "settings.screenshot.invalid")
        ))
        .small()
        .color(ui.visuals().error_fg_color),
        Some(ScreenshotFeedback::OpenFailed(detail)) => egui::RichText::new(format!(
            "{} {detail}",
            text(language, "screenshot.open_directory_failed")
        ))
        .small()
        .color(ui.visuals().error_fg_color),
        _ => return,
    };
    ui.add(egui::Label::new(label).wrap());
}

/// The feedback for the continuous-capture fields sits next to their shared
/// apply button, so it appears where the user just clicked.
fn capture_feedback(ui: &mut egui::Ui, language: Language, feedback: Option<&ScreenshotFeedback>) {
    let (key, color) = match feedback {
        Some(ScreenshotFeedback::LimitsApplied) => (
            "settings.screenshot.limits_applied",
            ui.visuals().text_color(),
        ),
        Some(ScreenshotFeedback::InvalidCount) => (
            "settings.screenshot.invalid_count",
            ui.visuals().error_fg_color,
        ),
        Some(ScreenshotFeedback::InvalidInterval) => (
            "settings.screenshot.invalid_interval",
            ui.visuals().error_fg_color,
        ),
        _ => return,
    };
    ui.label(
        egui::RichText::new(text(language, key))
            .small()
            .color(color),
    );
}

#[allow(clippy::too_many_lines)]
fn capture_behaviour_card(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
) {
    let saved_count = *view.screenshot_continuous_count;
    let saved_interval = *view.screenshot_continuous_interval_seconds;
    let mut count_text = state
        .screenshot_count_draft
        .clone()
        .unwrap_or_else(|| saved_count.to_string());
    let mut interval_text = state
        .screenshot_interval_draft
        .clone()
        .unwrap_or_else(|| saved_interval.to_string());

    components::card(
        ui,
        "📸",
        text(language, "settings.section.screenshot_capture"),
        |ui| {
            components::setting_row(
                ui,
                text(language, "settings.screenshot.auto_capture"),
                Some(text(language, "settings.screenshot.auto_capture_hint")),
                |ui| {
                    components::toggle(ui, view.screenshot_auto_capture);
                },
            );

            components::setting_row(
                ui,
                text(language, "settings.screenshot.continuous_count"),
                Some(text(language, "settings.screenshot.continuous_count_hint")),
                |ui| {
                    let edit = ui
                        .allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 32.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let edit = ui.add(
                                    egui::TextEdit::singleline(&mut count_text)
                                        .desired_width(76.0)
                                        .margin(egui::Margin::symmetric(10, 5))
                                        .char_limit(4),
                                );
                                ui.add_space(8.0);
                                ui.label(text(language, "settings.screenshot.count_unit"));
                                edit
                            },
                        )
                        .inner;
                    if edit.changed() {
                        state.screenshot_limits_feedback = None;
                        state.screenshot_pending_limits = None;
                    }
                },
            );

            components::setting_row(
                ui,
                text(language, "settings.screenshot.continuous_interval"),
                Some(text(
                    language,
                    "settings.screenshot.continuous_interval_hint",
                )),
                |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 36.0),
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut interval_text)
                                    .desired_width(76.0)
                                    .margin(egui::Margin::symmetric(10, 5))
                                    .char_limit(4),
                            );
                            if edit.changed() {
                                state.screenshot_limits_feedback = None;
                                state.screenshot_pending_limits = None;
                            }
                            ui.add_space(8.0);
                            ui.label(text(language, "settings.screenshot.interval_unit"));
                            ui.add_space(12.0);
                            let dirty = count_text.trim() != saved_count.to_string()
                                || interval_text.trim() != saved_interval.to_string();
                            let apply_clicked = ui
                                .add_enabled_ui(dirty, |ui| {
                                    components::large_primary_button(
                                        ui,
                                        text(language, "settings.screenshot.apply"),
                                    )
                                })
                                .inner
                                .clicked();
                            if apply_clicked {
                                match parse_continuous_capture(&count_text, &interval_text) {
                                    Ok((count, interval_seconds)) => {
                                        if state.apply_continuous_capture_draft(
                                            count,
                                            interval_seconds,
                                            view.screenshot_continuous_count,
                                            view.screenshot_continuous_interval_seconds,
                                        ) {
                                            count_text =
                                                view.screenshot_continuous_count.to_string();
                                            interval_text = view
                                                .screenshot_continuous_interval_seconds
                                                .to_string();
                                        }
                                    }
                                    Err(feedback) => {
                                        state.screenshot_pending_limits = None;
                                        state.screenshot_limits_feedback = Some(feedback);
                                    }
                                }
                            }
                            capture_feedback(
                                ui,
                                language,
                                state.screenshot_limits_feedback.as_ref(),
                            );
                        },
                    );
                },
            );

            if let Some((count, interval_seconds)) = state.screenshot_pending_limits {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(text(language, "settings.screenshot.confirm_high_count"))
                        .color(ui.visuals().warn_fg_color),
                );
                ui.label(format!(
                    "{}: {count} {}  ·  {}: {interval_seconds} {}",
                    text(language, "settings.screenshot.count_label"),
                    text(language, "settings.screenshot.count_unit"),
                    text(language, "settings.screenshot.interval_label"),
                    text(language, "settings.screenshot.interval_unit"),
                ));
                ui.horizontal(|ui| {
                    if components::outline_button(
                        ui,
                        text(language, "settings.screenshot.confirm_high_count_action"),
                    )
                    .clicked()
                    {
                        state.confirm_pending_continuous_capture(
                            view.screenshot_continuous_count,
                            view.screenshot_continuous_interval_seconds,
                        );
                        count_text = view.screenshot_continuous_count.to_string();
                        interval_text = view.screenshot_continuous_interval_seconds.to_string();
                    }
                    if components::outline_button(ui, text(language, "cancel")).clicked() {
                        state.screenshot_pending_limits = None;
                        state.screenshot_limits_feedback = None;
                    }
                });
            }
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(format!(
                    "{} 1–{}, {} 1–{} {}",
                    text(language, "settings.screenshot.limits_hint"),
                    CONTINUOUS_COUNT_MAX,
                    text(language, "settings.screenshot.interval_label"),
                    CONTINUOUS_MAX_INTERVAL_SECONDS,
                    text(language, "settings.screenshot.interval_unit"),
                ))
                .small()
                .weak(),
            );
        },
    );

    state.screenshot_count_draft =
        if count_text.trim() == view.screenshot_continuous_count.to_string() {
            None
        } else {
            Some(count_text)
        };
    state.screenshot_interval_draft =
        if interval_text.trim() == view.screenshot_continuous_interval_seconds.to_string() {
            None
        } else {
            Some(interval_text)
        };
}
