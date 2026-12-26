//! Small shared building blocks for the settings pages.

use eframe::egui;

use super::STACKED_BELOW_WIDTH;
use crate::theme;

/// A grouped card: a title above related settings. Fills the available width
/// with a slightly raised background from the current palette.
pub(crate) fn card<R>(
    ui: &mut egui::Ui,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let palette = theme::palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(palette.ai_bubble)
        .stroke(egui::Stroke::new(1.0, palette.bubble_stroke))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.set_max_width(width);
            ui.label(egui::RichText::new(title).size(14.5).strong());
            ui.add_space(10.0);
            add_contents(ui)
        })
        .inner
}

/// One setting row: a label (with optional hint) and its control. On narrow
/// windows the control stacks under the label instead of being squeezed.
pub(crate) fn setting_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: Option<&str>,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    if ui.available_width() < STACKED_BELOW_WIDTH {
        ui.label(egui::RichText::new(label).strong());
        if let Some(hint) = hint {
            ui.add(egui::Label::new(egui::RichText::new(hint).small().weak()).wrap());
        }
        ui.add_space(6.0);
        add_control(ui);
    } else {
        ui.horizontal_top(|ui| {
            let spacing = ui.spacing().item_spacing.x;
            let label_width = ((ui.available_width() - spacing) * 0.42).clamp(160.0, 300.0);
            ui.allocate_ui_with_layout(
                egui::vec2(label_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(label_width);
                    ui.label(egui::RichText::new(label).strong());
                    if let Some(hint) = hint {
                        ui.add(egui::Label::new(egui::RichText::new(hint).small().weak()).wrap());
                    }
                },
            );
            let control_width = (ui.available_width() - spacing).max(120.0);
            ui.allocate_ui_with_layout(
                egui::vec2(control_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(control_width);
                    add_control(ui);
                },
            );
        });
    }
    ui.add_space(12.0);
}
