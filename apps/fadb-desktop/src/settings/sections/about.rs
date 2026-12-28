//! "About" settings page: version, project links and license.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    settings::{SettingsAction, components},
};

pub(crate) fn show(ui: &mut egui::Ui, language: Language) -> Vec<SettingsAction> {
    components::card(ui, text(language, "settings.section.about"), |ui| {
        components::setting_row(ui, text(language, "version"), None, |ui| {
            ui.label(egui::RichText::new(format!("Fadb v{}", env!("CARGO_PKG_VERSION"))).strong());
        });
        components::setting_row(ui, text(language, "settings.about.links"), None, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("GitHub", "https://github.com/yeqing17/fadb");
                ui.hyperlink_to("Gitee", "https://gitee.com/yeqing_17/fadb");
            });
        });
        components::setting_row(ui, text(language, "settings.about.license"), None, |ui| {
            ui.label("MIT OR Apache-2.0");
        });
    });
    ui.add_space(18.0);
    ui.label(
        egui::RichText::new(text(language, "settings.changelog.title"))
            .size(14.5)
            .strong(),
    );
    ui.label(
        egui::RichText::new(text(language, "settings.changelog.description"))
            .size(12.0)
            .weak(),
    );
    ui.add_space(8.0);
    super::changelog::show(ui, language);
    Vec::new()
}
