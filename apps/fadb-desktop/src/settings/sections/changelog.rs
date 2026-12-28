//! Bundled release notes shown inside the "About" settings page as plain text
//! in collapsible version cards, newest first. Every entry starts collapsed.

use eframe::egui;

use crate::{
    i18n::{Language, text},
    settings::{
        SettingsAction, SettingsPanelState,
        changelog::{ChangelogEntry, ChangelogItem, entries},
        components,
    },
    theme,
};

const CHANGELOG_URL_GITHUB: &str = "https://github.com/yeqing17/fadb/blob/master/CHANGELOG.md";
const CHANGELOG_URL_GITEE: &str = "https://gitee.com/yeqing_17/fadb/blob/master/CHANGELOG.md";

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
) -> Vec<SettingsAction> {
    if language == Language::English {
        ui.label(
            egui::RichText::new(text(language, "settings.changelog.english_note"))
                .size(12.0)
                .weak(),
        );
        ui.add_space(8.0);
    }
    let all = entries();
    let visible = state.visible_changelog_count();
    for entry in all.iter().take(visible) {
        show_entry(ui, language, entry);
        ui.add_space(8.0);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if visible < all.len()
            && components::outline_button(ui, text(language, "settings.changelog.load_more"))
                .clicked()
        {
            state.load_more_changelog();
        }
        if components::outline_button(ui, text(language, "settings.changelog.view_github"))
            .clicked()
        {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(CHANGELOG_URL_GITHUB));
        }
        if components::outline_button(ui, text(language, "settings.changelog.view_gitee")).clicked()
        {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(CHANGELOG_URL_GITEE));
        }
    });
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
                false,
            );
            let open = state.is_open();
            let header = ui
                .horizontal(|ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.x = 8.0;
                    paint_triangle(ui, open);
                    ui.label(
                        egui::RichText::new(entry_title(language, entry))
                            .size(15.0)
                            .strong(),
                    );
                    if entry.is_current() {
                        badge(ui, text(language, "settings.current_version"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(date) = entry.date.as_deref() {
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
                    .color(components::accent(ui)),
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

/// Painted rather than a font glyph so the expand/collapse marker looks the
/// same on every machine; points right when collapsed and down when expanded.
fn paint_triangle(ui: &mut egui::Ui, open: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 16.0), egui::Sense::hover());
    let center = rect.center();
    let size = 5.5;
    let points = if open {
        vec![
            egui::pos2(center.x - size, center.y - size * 0.55),
            egui::pos2(center.x + size, center.y - size * 0.55),
            egui::pos2(center.x, center.y + size * 0.65),
        ]
    } else {
        vec![
            egui::pos2(center.x - size * 0.55, center.y - size),
            egui::pos2(center.x + size * 0.65, center.y),
            egui::pos2(center.x - size * 0.55, center.y + size),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        components::accent(ui),
        egui::Stroke::NONE,
    ));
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
    let fill = components::accent(ui);
    let text_color = components::on_accent(ui);
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).size(11.0).color(text_color));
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

    fn collect_texts(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.job.text.clone()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_texts(shape, texts);
                }
            }
            _ => {}
        }
    }

    fn collect_triangles(shape: &egui::Shape, triangles: &mut Vec<Vec<egui::Pos2>>) {
        match shape {
            egui::Shape::Path(path) if path.closed && path.points.len() == 3 => {
                triangles.push(path.points.clone());
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_triangles(shape, triangles);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn every_entry_starts_collapsed_in_both_languages() {
        for language in [Language::Chinese, Language::English] {
            let context = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 6000.0),
                )),
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut state = SettingsPanelState::default();
            let output = context.run(input, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    actions = show(ui, language, &mut state);
                });
            });
            assert!(actions.is_empty());
            let mut texts = Vec::new();
            let mut triangles = Vec::new();
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
                collect_triangles(&clipped.shape, &mut triangles);
            }
            let title = format!("v{}", env!("CARGO_PKG_VERSION"));
            assert!(
                texts.iter().any(|text| text == &title),
                "the current release header is listed"
            );
            assert_eq!(
                triangles.len(),
                state.visible_changelog_count(),
                "every visible version row shows a painted triangle"
            );
            assert!(
                triangles
                    .iter()
                    .all(|points| (points[0].x - points[2].x).abs() < 0.01),
                "every triangle points right while the rows are collapsed"
            );
            assert!(
                !texts.iter().any(|text| text == "•"),
                "release note bodies stay hidden until expanded"
            );
        }
    }

    #[test]
    fn changelog_starts_with_one_page_and_loads_more_until_exhausted() {
        let total = entries().len();
        assert!(total > 5, "the bundled changelog spans several releases");
        let mut state = SettingsPanelState::default();
        assert_eq!(state.visible_changelog_count(), 5);
        state.load_more_changelog();
        assert_eq!(state.visible_changelog_count(), 10.min(total));
        for _ in 0..100 {
            state.load_more_changelog();
        }
        assert_eq!(state.visible_changelog_count(), total);
    }
}
