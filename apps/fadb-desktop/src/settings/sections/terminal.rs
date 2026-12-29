//! "Terminal" settings page: how the terminal connects when it opens.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    quick_commands,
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
    ui.add_space(14.0);
    components::card(
        ui,
        "⚡",
        text(language, "settings.section.quick_commands"),
        |ui| {
            quick_commands::show_editor(ui, language, &mut *view.quick_commands);
        },
    );
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::UpdateStatus,
        panels::{assistant::AiSettingsForm, files::FileSizeUnit},
    };

    fn painted_texts(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn terminal_page_exposes_the_quick_command_editor() {
        let context = egui::Context::default();
        let mut language = Language::Chinese;
        let mut dark_mode = true;
        let mut terminal_auto_connect = true;
        let mut file_size_unit = FileSizeUnit::default();
        let mut screenshot_directory = String::new();
        let mut screenshot_auto_capture = true;
        let mut screenshot_continuous_count = 10_u32;
        let mut screenshot_continuous_interval_seconds = 2_u64;
        let mut diagnostics_open = false;
        let status = UpdateStatus::Idle;
        let mut auto_check = true;
        let mut ai_form = AiSettingsForm::default();
        let mut quick_commands = quick_commands::QuickCommandStore::default();
        let mut view = SettingsView {
            language: &mut language,
            dark_mode: &mut dark_mode,
            terminal_auto_connect: &mut terminal_auto_connect,
            file_size_unit: &mut file_size_unit,
            screenshot_directory: &mut screenshot_directory,
            screenshot_auto_capture: &mut screenshot_auto_capture,
            screenshot_continuous_count: &mut screenshot_continuous_count,
            screenshot_continuous_interval_seconds: &mut screenshot_continuous_interval_seconds,
            adb_path: Some("adb"),
            diagnostics_open: &mut diagnostics_open,
            update_status: &status,
            auto_check: &mut auto_check,
            ai_form: &mut ai_form,
            quick_commands: &mut quick_commands,
        };
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1180.0, 760.0),
            )),
            ..Default::default()
        };
        let output = context.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, Language::Chinese, &mut view);
            });
        });
        let texts = painted_texts(&output);
        for expected in ["快捷命令", "安卓版本", "新增", "导入…", "导出…"] {
            assert!(
                texts.iter().any(|painted| painted == expected),
                "terminal page should paint {expected:?}, painted: {texts:?}"
            );
        }
    }
}
