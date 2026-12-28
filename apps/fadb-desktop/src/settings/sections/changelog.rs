//! "Changelog" settings page: the bundled release notes as plain text inside
//! collapsible version cards, newest first.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    settings::{
        SettingsAction,
        changelog::{ChangelogEntry, ChangelogItem, entries},
    },
    theme,
};

pub(crate) fn show(ui: &mut egui::Ui, language: Language) -> Vec<SettingsAction> {
    ui.label(
        egui::RichText::new(format!(
            "{}  v{}",
            text(language, "settings.current_version"),
            env!("CARGO_PKG_VERSION")
        ))
        .size(12.5)
        .weak(),
    );
    if language == Language::English {
        ui.label(
            egui::RichText::new(text(language, "settings.changelog.english_note"))
                .size(12.0)
                .weak(),
        );
    }
    ui.add_space(10.0);
    for entry in entries() {
        show_entry(ui, language, entry);
        ui.add_space(8.0);
    }
    Vec::new()
}

fn show_entry(ui: &mut egui::Ui, language: Language, entry: &ChangelogEntry) {
    let palette = theme::palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(palette.ai_bubble)
        .stroke(egui::Stroke::new(1.0, palette.bubble_stroke))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(16, 10))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.set_max_width(width);
            let id = ui.make_persistent_id(("settings-changelog-entry", entry.id.as_str()));
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                entry.is_current(),
            );
            let open = state.is_open();
            let header = ui
                .horizontal(|ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        egui::RichText::new(entry_title(language, entry))
                            .size(15.0)
                            .strong(),
                    );
                    if entry.is_current() {
                        badge(ui, text(language, "settings.current_version"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(if open { "▾" } else { "▸" })
                                .size(13.0)
                                .weak(),
                        );
                        if let Some(date) = entry.date.as_deref() {
                            ui.add_space(2.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {date}",
                                    text(language, "settings.changelog.released")
                                ))
                                .size(12.5)
                                .weak(),
                            );
                        }
                    });
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if header.clicked() {
                state.toggle(ui);
            }
            state.show_body_unindented(ui, |ui| {
                show_body(ui, language, entry);
            });
        });
}

fn show_body(ui: &mut egui::Ui, language: Language, entry: &ChangelogEntry) {
    ui.add_space(8.0);
    for note in &entry.notes {
        ui.add(egui::Label::new(egui::RichText::new(note).size(12.5).weak()).wrap());
        ui.add_space(6.0);
    }
    for section in &entry.sections {
        if !section.title.is_empty() {
            ui.label(
                egui::RichText::new(section_title(language, &section.title))
                    .size(13.5)
                    .strong()
                    .color(theme::ACCENT),
            );
            ui.add_space(4.0);
        }
        for item in &section.items {
            show_item(ui, item);
            ui.add_space(4.0);
        }
        ui.add_space(6.0);
    }
    ui.add_space(2.0);
}

fn show_item(ui: &mut egui::Ui, item: &ChangelogItem) {
    bullet(ui, &item.text, 0.0);
    for child in &item.children {
        bullet(ui, child, 16.0);
    }
}

fn bullet(ui: &mut egui::Ui, text: &str, indent: f32) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if indent > 0.0 {
            ui.add_space(indent);
        }
        ui.label(egui::RichText::new("•").size(13.0).weak());
        ui.add(egui::Label::new(egui::RichText::new(text).size(13.0)).wrap());
    });
}

fn badge(ui: &mut egui::Ui, label: &str) {
    let palette = theme::palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(palette.chip_fill)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).size(11.0).color(theme::ACCENT));
        });
}

fn entry_title(language: Language, entry: &ChangelogEntry) -> String {
    match &entry.version {
        Some(version) => format!("v{version}"),
        None => text(language, "settings.changelog.unreleased").to_owned(),
    }
}

fn section_title(language: Language, title: &str) -> String {
    let key = match title {
        "新增" => "settings.changelog.added",
        "变更" => "settings.changelog.changed",
        "修复" => "settings.changelog.fixed",
        "移除" => "settings.changelog.removed",
        _ => return title.to_owned(),
    };
    text(language, key).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_renders_without_offering_actions() {
        for language in [Language::Chinese, Language::English] {
            let context = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 1000.0),
                )),
                ..Default::default()
            };
            let mut actions = Vec::new();
            let _ = context.run(input, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    actions = show(ui, language);
                });
            });
            assert!(actions.is_empty());
        }
    }
}
