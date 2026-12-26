//! The left category rail of the settings workspace. It stays fixed while
//! the content column on the right scrolls on its own.

use eframe::egui;

use super::{SettingsCategory, SettingsPanelState};
use crate::{
    i18n::{Language, text},
    theme,
};

const NAVIGATION_WIDTH: f32 = 190.0;

pub(crate) fn show(context: &egui::Context, state: &mut SettingsPanelState, language: Language) {
    egui::SidePanel::left("settings-navigation")
        .exact_width(NAVIGATION_WIDTH)
        .resizable(false)
        .show(context, |ui| {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(text(language, "settings"))
                    .size(20.0)
                    .strong(),
            );
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for category in SettingsCategory::ALL {
                        let selected = state.active == category;
                        let label =
                            format!("{}   {}", category.icon(), text(language, category.key()));
                        let button = egui::Button::selectable(
                            selected,
                            egui::RichText::new(label).size(13.5),
                        )
                        .min_size(egui::vec2(ui.available_width(), 0.0))
                        .corner_radius(egui::CornerRadius::same(8));
                        let response = ui.add(button);
                        if selected {
                            let marker = egui::Rect::from_min_size(
                                response.rect.left_top(),
                                egui::vec2(3.0, response.rect.height()),
                            );
                            ui.painter().rect_filled(
                                marker,
                                egui::CornerRadius::same(2),
                                theme::ACCENT,
                            );
                        }
                        if response.clicked() {
                            state.active = category;
                        }
                    }
                });
        });
}
