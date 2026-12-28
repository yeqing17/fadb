//! "About" settings page: version, project links and license.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    settings::{SettingsAction, SettingsPanelState, components},
};

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
) -> Vec<SettingsAction> {
    components::card(ui, "ℹ", text(language, "settings.section.about"), |ui| {
        let version_label = text(language, "version");
        let links_label = text(language, "settings.about.links");
        let license_label = text(language, "settings.about.license");
        let label_width =
            components::label_column_width(ui, &[version_label, links_label, license_label]);
        components::setting_row_aligned(ui, version_label, None, label_width, |ui| {
            ui.label(egui::RichText::new(format!("Fadb v{}", env!("CARGO_PKG_VERSION"))).strong());
        });
        components::setting_row_aligned(ui, links_label, None, label_width, |ui| {
            ui.horizontal_wrapped(|ui| {
                if components::outline_button(ui, "GitHub")
                    .on_hover_text("yeqing17/fadb")
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://github.com/yeqing17/fadb"));
                }
                if components::outline_button(ui, "Gitee")
                    .on_hover_text("yeqing_17/fadb")
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://gitee.com/yeqing_17/fadb"));
                }
            });
        });
        components::setting_row_aligned(ui, license_label, None, label_width, |ui| {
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
    super::changelog::show(ui, language, state);
    Vec::new()
}
