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
    components::card(ui, "📁", text(language, "settings.section.files"), |ui| {
        components::setting_row(ui, text(language, "settings.file_size_unit"), None, |ui| {
            let options: Vec<(&str, &str)> = FileSizeUnit::ALL
                .iter()
                .map(|unit| ("", unit.symbol()))
                .collect();
            let selected = FileSizeUnit::ALL
                .iter()
                .position(|unit| unit.symbol() == view.file_size_unit.symbol())
                .unwrap_or_default();
            if let Some(index) = components::segmented(ui, &options, selected) {
                *view.file_size_unit = FileSizeUnit::ALL[index];
            }
        });
    });
    Vec::new()
}
