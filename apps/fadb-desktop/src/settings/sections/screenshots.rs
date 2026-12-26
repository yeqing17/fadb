//! "Screenshots" settings page: the save folder, validated before it replaces
//! the working value, plus browsing and opening the folder.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    settings::{
        ScreenshotFeedback, SettingsAction, SettingsPanelState, SettingsView, components,
        resolve_screenshot_directory,
    },
};

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    let saved = view.screenshot_directory.clone();
    let mut text_value = state
        .screenshot_draft
        .clone()
        .unwrap_or_else(|| saved.clone());

    components::card(ui, text(language, "settings.section.screenshots"), |ui| {
        components::setting_row(
            ui,
            text(language, "settings.screenshot_directory"),
            Some(text(language, "settings.screenshot_directory_hint")),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    let hint = resolve_screenshot_directory(&text_value)
                        .display()
                        .to_string();
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut text_value)
                            .desired_width(280.0)
                            .hint_text(hint),
                    );
                    if edit.changed() {
                        state.screenshot_feedback = None;
                    }
                    if ui
                        .button(text(language, "settings.screenshot.browse"))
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
                        .add_enabled(
                            dirty,
                            egui::Button::new(text(language, "settings.screenshot.apply")),
                        )
                        .clicked()
                        && state.apply_screenshot_draft(&text_value, view.screenshot_directory)
                    {
                        text_value.clone_from(view.screenshot_directory);
                    }
                    if ui
                        .button(text(language, "screenshot_open_directory"))
                        .clicked()
                    {
                        let directory = resolve_screenshot_directory(view.screenshot_directory);
                        if let Err(error) = crate::panels::screenshot::open_directory(&directory) {
                            state.screenshot_feedback =
                                Some(ScreenshotFeedback::OpenFailed(error.to_string()));
                        }
                    }
                });
                match &state.screenshot_feedback {
                    Some(ScreenshotFeedback::Applied) => {
                        ui.label(
                            egui::RichText::new(text(language, "settings.screenshot.applied"))
                                .small()
                                .color(crate::theme::ACCENT),
                        );
                    }
                    Some(ScreenshotFeedback::Failed(detail)) => {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {detail}",
                                text(language, "settings.screenshot.invalid")
                            ))
                            .small()
                            .color(ui.visuals().error_fg_color),
                        );
                    }
                    Some(ScreenshotFeedback::OpenFailed(detail)) => {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {detail}",
                                text(language, "screenshot.open_directory_failed")
                            ))
                            .small()
                            .color(ui.visuals().error_fg_color),
                        );
                    }
                    None => {}
                }
            },
        );
    });

    state.screenshot_draft = if text_value.trim() == view.screenshot_directory.trim() {
        None
    } else {
        Some(text_value)
    };
    Vec::new()
}
