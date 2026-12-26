//! "Files" settings page: how files are displayed.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    panels::files::FileSizeUnit,
    settings::{SettingsAction, SettingsView, components},
};

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    components::card(ui, text(language, "settings.section.files"), |ui| {
        components::setting_row(ui, text(language, "settings.file_size_unit"), None, |ui| {
            egui::ComboBox::from_id_salt("settings-file-size-unit")
                .selected_text(view.file_size_unit.symbol())
                .show_ui(ui, |ui| {
                    for unit in FileSizeUnit::ALL {
                        ui.selectable_value(&mut *view.file_size_unit, unit, unit.symbol());
                    }
                });
        });
    });
    Vec::new()
}
