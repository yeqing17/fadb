//! AI assistant dock. Provider settings live in the in-window settings
//! workspace (opened on its AI page from the dock's Configure entry).
//!
//! Both surfaces are rendered in-window on purpose. A separate OS viewport
//! (tried before) fights the platform's window management: creation flashes,
//! a duplicate Alt+Tab/taskbar entry, and ownership hacks to glue the two
//! windows together. An in-window dock has none of those failure modes and is
//! truly one surface with the rest of the app.

use eframe::egui;

use super::FadbApp;
use crate::panels::assistant;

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
}
