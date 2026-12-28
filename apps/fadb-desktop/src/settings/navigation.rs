//! The left category rail of the settings workspace. It stays fixed while
//! the content column on the right scrolls on its own.

use eframe::egui;

use super::{SettingsAction, SettingsCategory, SettingsPanelState};
use crate::{
    i18n::{Language, text},
    theme,
};

const NAVIGATION_WIDTH: f32 = 224.0;
const NAVIGATION_ITEM_HEIGHT: f32 = 42.0;

pub(crate) fn show(
    context: &egui::Context,
    state: &mut SettingsPanelState,
    language: Language,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();
    let palette = theme::palette(context.theme() == egui::Theme::Dark);
    egui::SidePanel::left("settings-navigation")
        .exact_width(NAVIGATION_WIDTH)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(palette.central_fill)
                .inner_margin(egui::Margin::symmetric(14, 18)),
        )
        .show(context, |ui| {
            let footer_height = 122.0;
            let list_height = (ui.available_height() - footer_height).max(80.0);
            egui::ScrollArea::vertical()
                .id_salt("settings-navigation-list")
                .max_height(list_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for category in SettingsCategory::ALL {
                        if navigation_item(ui, category, state.active == category, language) {
                            state.active = category;
                        }
                        ui.add_space(4.0);
                    }
                });
            let remaining = ui.available_height();
            ui.add_space((remaining - 114.0).max(8.0));
            version_card(ui, language, &palette, &mut actions);
        });
    actions
}

fn navigation_item(
    ui: &mut egui::Ui,
    category: SettingsCategory,
    selected: bool,
    language: Language,
) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, NAVIGATION_ITEM_HEIGHT),
        egui::Sense::click(),
    );
    let hovered = response.hovered();
    let background = if selected {
        super::components::accent(ui)
    } else if hovered {
        super::components::row_hover_fill(ui.visuals().dark_mode)
    } else {
        egui::Color32::TRANSPARENT
    };
    if background != egui::Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(10), background);
    }
    let text_color = if selected {
        super::components::on_accent(ui)
    } else if hovered {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    ui.painter().text(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        category.icon(),
        egui::FontId::proportional(16.0),
        text_color,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 44.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text(language, category.key()),
        egui::FontId::proportional(14.0),
        text_color,
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.clicked()
}

fn version_card(
    ui: &mut egui::Ui,
    language: Language,
    palette: &theme::Palette,
    actions: &mut Vec<SettingsAction>,
) {
    egui::Frame::new()
        .fill(palette.ai_bubble)
        .stroke(egui::Stroke::new(1.0, palette.bubble_stroke))
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.label(
                egui::RichText::new(format!("Fadb v{}", env!("CARGO_PKG_VERSION")))
                    .size(13.5)
                    .strong(),
            );
            ui.add_space(3.0);
            ui.label(
                egui::RichText::new(text(language, "settings.navigation.tagline"))
                    .size(11.5)
                    .weak(),
            );
            ui.add_space(8.0);
            let check = super::components::link_button(
                ui,
                &format!("{}  →", text(language, "settings.navigation.check_updates")),
            );
            if check.clicked() {
                actions.push(SettingsAction::CheckForUpdates);
            }
        });
}
