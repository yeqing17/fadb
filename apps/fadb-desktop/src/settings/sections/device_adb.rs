//! "Devices & ADB" settings page: ADB information and official links.

use eframe::egui;

use crate::{
    i18n::{Language, adb_download_url, text},
    settings::{SettingsAction, SettingsView, components},
};

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    components::card(ui, text(language, "settings.section.adb"), |ui| {
        components::setting_row(ui, text(language, "diagnostics"), None, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(view.adb_path.unwrap_or_else(|| text(language, "unknown")));
                let toggle = if *view.diagnostics_open {
                    "hide"
                } else {
                    "details"
                };
                if ui.button(text(language, toggle)).clicked() {
                    *view.diagnostics_open = !*view.diagnostics_open;
                }
            });
        });
        components::setting_row(ui, text(language, "adb_download"), None, |ui| {
            if ui.button(text(language, "adb_download_link")).clicked() {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab(adb_download_url(language)));
            }
        });
    });
    Vec::new()
}
