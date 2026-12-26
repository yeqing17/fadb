//! "General" settings page: appearance, startup behaviour and updates.

use eframe::egui;

use crate::{
    app::UpdateStatus,
    i18n::{Language, text},
    settings::{SettingsAction, SettingsView, components},
};

#[allow(clippy::too_many_lines)]
pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();

    components::card(ui, text(language, "appearance"), |ui| {
        components::setting_row(ui, text(language, "theme"), None, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(!*view.dark_mode, text(language, "light"))
                    .clicked()
                    && *view.dark_mode
                {
                    *view.dark_mode = false;
                    ui.ctx().set_theme(egui::ThemePreference::Light);
                }
                if ui
                    .selectable_label(*view.dark_mode, text(language, "dark"))
                    .clicked()
                    && !*view.dark_mode
                {
                    *view.dark_mode = true;
                    ui.ctx().set_theme(egui::ThemePreference::Dark);
                }
            });
        });
        components::setting_row(ui, text(language, "language"), None, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(*view.language == Language::Chinese, "中文")
                    .clicked()
                {
                    *view.language = Language::Chinese;
                }
                if ui
                    .selectable_label(*view.language == Language::English, "English")
                    .clicked()
                {
                    *view.language = Language::English;
                }
            });
        });
    });
    ui.add_space(14.0);

    components::card(ui, text(language, "settings.section.startup"), |ui| {
        components::setting_row(
            ui,
            text(language, "settings.auto_check_updates"),
            None,
            |ui| {
                ui.checkbox(&mut *view.auto_check, "");
            },
        );
    });
    ui.add_space(14.0);

    components::card(ui, text(language, "settings.section.update"), |ui| {
        components::setting_row(ui, text(language, "settings.current_version"), None, |ui| {
            ui.label(egui::RichText::new(format!("Fadb v{}", env!("CARGO_PKG_VERSION"))).strong());
        });
        components::setting_row(ui, text(language, "settings.check_updates"), None, |ui| {
            let busy = matches!(
                view.update_status,
                UpdateStatus::Downloading { .. } | UpdateStatus::Downloaded
            );
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(text(language, "settings.check_now")),
                )
                .clicked()
            {
                actions.push(SettingsAction::CheckForUpdates);
            }
            update_status_cell(ui, language, view.update_status, &mut actions);
        });
    });

    actions
}

/// Mirrors the old settings-window update row, but reports clicks as actions
/// instead of touching the runtime or the stored update status directly.
#[allow(clippy::cast_precision_loss)]
fn update_status_cell(
    ui: &mut egui::Ui,
    language: Language,
    status: &UpdateStatus,
    actions: &mut Vec<SettingsAction>,
) {
    match status {
        UpdateStatus::Idle => {
            ui.label(
                egui::RichText::new(text(language, "settings.update.idle"))
                    .small()
                    .weak(),
            );
        }
        UpdateStatus::Checking => {
            ui.label(text(language, "update.checking"));
        }
        UpdateStatus::UpToDate => {
            ui.label(text(language, "update.up_to_date"));
        }
        UpdateStatus::Available(info) => {
            ui.label(format!(
                "{} v{}",
                text(language, "update.available"),
                info.version
            ));
            ui.horizontal_wrapped(|ui| {
                if info.asset_url.is_some()
                    && ui.button(text(language, "update.download")).clicked()
                {
                    actions.push(SettingsAction::DownloadUpdate(info.clone()));
                }
                if ui.button(text(language, "update.open_releases")).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(info.url.clone()));
                }
            });
        }
        UpdateStatus::Downloading {
            info,
            received,
            total,
        } => {
            let (value, indeterminate) = match total {
                Some(total) if *total > 0 => {
                    ((*received as f32 / *total as f32).clamp(0.0, 1.0), false)
                }
                _ => (0.0, true),
            };
            ui.add(
                egui::ProgressBar::new(value)
                    .animate(indeterminate)
                    .desired_width(160.0),
            );
            if ui
                .button(text(language, "update.cancel_download"))
                .clicked()
            {
                actions.push(SettingsAction::CancelUpdateDownload(info.clone()));
            }
        }
        UpdateStatus::Downloaded => {
            if ui.button(text(language, "update.restart")).clicked() {
                actions.push(SettingsAction::RestartToUpdate);
            }
        }
        UpdateStatus::Failed {
            message_key,
            detail,
            hint_key,
        } => {
            ui.vertical(|ui| {
                ui.label(format!("{} ({detail})", text(language, message_key)));
                ui.small(text(language, hint_key));
            });
        }
    }
}
