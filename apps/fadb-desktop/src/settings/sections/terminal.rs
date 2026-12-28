//! "Terminal" settings page: how the terminal connects when it opens.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    settings::{SettingsAction, SettingsView, components},
};

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    components::card(
        ui,
        "💻",
        text(language, "settings.section.terminal"),
        |ui| {
            components::setting_row(
                ui,
                text(language, "settings.auto_connect_terminal"),
                Some(text(language, "settings.auto_connect_terminal_hint")),
                |ui| {
                    components::toggle(ui, &mut *view.terminal_auto_connect);
                },
            );
        },
    );
    Vec::new()
}
