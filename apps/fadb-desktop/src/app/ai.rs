//! AI assistant dock and its settings window.
//!
//! Both surfaces are rendered in-window on purpose. A separate OS viewport
//! (tried before) fights the platform's window management: creation flashes,
//! a duplicate Alt+Tab/taskbar entry, and ownership hacks to glue the two
//! windows together. An in-window dock has none of those failure modes and is
//! truly one surface with the rest of the app.

use eframe::egui::{self, RichText};
use fadb_domain::{BackendCommand, BridgeError};

use super::FadbApp;
use crate::{i18n::text, panels::assistant, theme};

impl FadbApp {
    /// The assistant dock: a resizable panel on the right of the main window.
    pub(super) fn assistant_dock(&mut self, context: &egui::Context) {
        let language = self.language;
        let assistant = &mut self.assistant;
        let mut commands = Vec::new();
        egui::SidePanel::right("assistant-dock")
            .resizable(true)
            .default_width(340.0)
            .width_range(280.0..=640.0)
            .show(context, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        commands = assistant::show(ui, language, assistant);
                    });
            });
        if self.assistant.close_requested {
            self.assistant_open = false;
            self.assistant.close_requested = false;
        }
        for command in commands {
            self.send(command);
        }
    }

    /// The AI provider settings form: endpoint, model, API key and timeout.
    pub(super) fn ai_settings_window(&mut self, context: &egui::Context) {
        let mut open = self.windows.ai_settings;
        egui::Window::new(text(self.language, "ai_settings"))
            .open(&mut open)
            .default_width(440.0)
            .show(context, |ui| {
                ui.small(text(self.language, "ai_settings_hint"));
                ui.add_space(8.0);
                egui::Grid::new("ai-settings-grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(text(self.language, "ai_endpoint"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.endpoint)
                                .desired_width(280.0)
                                .hint_text("https://api.openai.com/v1"),
                        );
                        ui.end_row();
                        ui.label(text(self.language, "ai_model_name"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.model)
                                .desired_width(280.0)
                                .hint_text("gpt-4o-mini / deepseek-chat / glm-4.6"),
                        );
                        ui.end_row();
                        ui.label(text(self.language, "ai_api_key"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.api_key)
                                .desired_width(280.0)
                                .password(true),
                        );
                        ui.end_row();
                        ui.label(text(self.language, "ai_timeout_seconds"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.timeout)
                                .desired_width(80.0)
                                .hint_text("30"),
                        );
                        ui.end_row();
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let save = egui::Button::new(
                        RichText::new(text(self.language, "ai_save"))
                            .strong()
                            .color(theme::palette(ui.visuals().dark_mode).on_accent),
                    )
                    .fill(theme::ACCENT)
                    .corner_radius(8.0);
                    if ui.add(save).clicked() {
                        match self.ai_form.to_settings() {
                            Some(settings) => {
                                self.send(BackendCommand::ConfigureAi(Some(settings)));
                            }
                            None => {
                                self.last_error =
                                    Some(BridgeError::invalid_input("ai.settings_invalid"));
                            }
                        }
                    }
                    if ui.button(text(self.language, "ai_disable")).clicked() {
                        self.send(BackendCommand::ConfigureAi(None));
                    }
                });
            });
        self.windows.ai_settings = open;
    }
}
