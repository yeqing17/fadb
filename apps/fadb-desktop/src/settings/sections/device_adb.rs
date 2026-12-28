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
    components::card(ui, "📱", text(language, "settings.section.adb"), |ui| {
        let labels = [
            text(language, "diagnostics"),
            text(language, "adb_download"),
        ];
        let label_width = components::label_column_width(ui, &labels);
        components::setting_row_aligned(ui, labels[0], None, label_width, |ui| {
            ui.horizontal_centered(|ui| {
                // Keep the path on the row's centre line and leave room for
                // the detail button; a long path is truncated, never pushed
                // out of the card.
                let path = view.adb_path.unwrap_or_else(|| text(language, "unknown"));
                let path_width = (ui.available_width() - 96.0).max(60.0);
                ui.scope(|ui| {
                    ui.set_max_width(path_width);
                    ui.add(egui::Label::new(path).truncate());
                });
                let toggle = if *view.diagnostics_open {
                    "hide"
                } else {
                    "details"
                };
                if components::outline_button(ui, text(language, toggle)).clicked() {
                    *view.diagnostics_open = !*view.diagnostics_open;
                }
            });
        });
        components::setting_row_aligned(ui, labels[1], None, label_width, |ui| {
            if components::outline_button(ui, text(language, "adb_download_link")).clicked() {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab(adb_download_url(language)));
            }
        });
    });
    Vec::new()
}
