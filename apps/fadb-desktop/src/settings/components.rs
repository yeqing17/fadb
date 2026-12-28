//! Small shared building blocks for the settings pages.

use eframe::egui;

use super::STACKED_BELOW_WIDTH;
use crate::theme;

/// Clear blue accent from the settings design reference, paired with white text
/// in the dark theme (the light theme uses a slightly deeper blue so white text
/// still reads well on the pale background).
pub(crate) fn accent(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(0x2b, 0x6f, 0xf4)
    } else {
        egui::Color32::from_rgb(0x1f, 0x5f, 0xd6)
    }
}

/// Foreground that sits on top of [`accent`]: white text like the design.
pub(crate) fn on_accent(_ui: &egui::Ui) -> egui::Color32 {
    egui::Color32::from_rgb(0xf6, 0xf8, 0xfb)
}

/// Brighter accent shown beneath the pointer or keyboard focus.
pub(crate) fn hover_accent(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(0x41, 0x82, 0xff)
    } else {
        egui::Color32::from_rgb(0x2c, 0x70, 0xef)
    }
}

/// Darker accent shown while a button is being pressed.
fn pressed_accent(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(0x1f, 0x57, 0xd0)
    } else {
        egui::Color32::from_rgb(0x1a, 0x4e, 0xb5)
    }
}

/// Soft blue wash for hovered list rows (navigation entries, changelog rows).
pub(crate) fn row_hover_fill(dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        egui::Color32::from_rgb(30, 44, 76)
    } else {
        egui::Color32::from_rgb(222, 231, 250)
    }
}

/// Makes egui's own buttons use the settings workspace colours, including the
/// hover, pressed and keyboard-focus states. Setting an explicit `.fill()` on a
/// button freezes its idle colour, so widget visuals are the way to keep state
/// feedback visible.
fn style_outline_button(ui: &mut egui::Ui) {
    let palette = theme::palette(ui.visuals().dark_mode);
    let accent = accent(ui);
    let text_color = ui.visuals().text_color();
    let on_accent = on_accent(ui);
    let pressed = pressed_accent(ui);
    let widgets = &mut ui.style_mut().visuals.widgets;
    for (visuals, fill, stroke, text) in [
        (
            &mut widgets.inactive,
            palette.chip_fill,
            egui::Stroke::new(1.0, palette.bubble_stroke),
            text_color,
        ),
        (
            &mut widgets.hovered,
            accent,
            egui::Stroke::new(1.0, accent),
            on_accent,
        ),
        (
            &mut widgets.active,
            pressed,
            egui::Stroke::new(1.0, pressed),
            on_accent,
        ),
    ] {
        visuals.weak_bg_fill = fill;
        visuals.bg_fill = fill;
        visuals.bg_stroke = stroke;
        visuals.fg_stroke = egui::Stroke::new(1.0, text);
        visuals.expansion = 0.0;
    }
}

/// Runs `add_contents` with the outline button visuals active. Useful for
/// widgets that paint their own button frame, such as `ComboBox`.
pub(crate) fn with_outline_button_style<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.scope(|ui| {
        style_outline_button(ui);
        add_contents(ui)
    })
    .inner
}

/// Same idea as [`style_outline_button`] for the filled primary action.
fn style_primary_button(ui: &mut egui::Ui) {
    let accent = accent(ui);
    let on_accent = on_accent(ui);
    let hovered = hover_accent(ui);
    let pressed = pressed_accent(ui);
    let widgets = &mut ui.style_mut().visuals.widgets;
    for (visuals, fill) in [
        (&mut widgets.inactive, accent),
        (&mut widgets.hovered, hovered),
        (&mut widgets.active, pressed),
    ] {
        visuals.weak_bg_fill = fill;
        visuals.bg_fill = fill;
        visuals.bg_stroke = egui::Stroke::NONE;
        visuals.fg_stroke = egui::Stroke::new(1.2, on_accent);
        visuals.expansion = 0.0;
    }
}

/// Rounded placeholder for a switch that is switched off.
fn switch_off_fill(dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        egui::Color32::from_rgb(70, 74, 86)
    } else {
        egui::Color32::from_rgb(198, 203, 214)
    }
}

/// The "off" track brightens under the pointer so the switch reads as clickable.
fn switch_hover_fill(dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        egui::Color32::from_rgb(96, 102, 124)
    } else {
        egui::Color32::from_rgb(160, 168, 188)
    }
}

/// A grouped card led by a small icon and a section title. Fills the
/// available width with a slightly raised background from the current palette.
pub(crate) fn card<R>(
    ui: &mut egui::Ui,
    icon: &str,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let palette = theme::palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(palette.ai_bubble)
        .stroke(egui::Stroke::new(1.0, palette.bubble_stroke))
        .corner_radius(16)
        .inner_margin(egui::Margin {
            left: 22,
            right: 22,
            top: 18,
            bottom: 12,
        })
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.set_max_width(width);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(egui::RichText::new(icon).size(18.0));
                ui.label(egui::RichText::new(title).size(17.5).strong());
            });
            ui.add_space(16.0);
            add_contents(ui)
        })
        .inner
}

/// Natural on-screen width of a label at the row-label font size.
fn natural_label_width(ui: &egui::Ui, label: &str) -> f32 {
    ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(13.5),
                egui::Color32::WHITE,
            )
            .rect
            .width()
    })
}

/// Shared label column width for a group of rows. Pass the result to
/// [`setting_row_aligned`] so that every control in the group starts at the
/// same x position, regardless of how long each individual label is.
pub(crate) fn label_column_width(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let natural = labels
        .iter()
        .map(|label| natural_label_width(ui, label))
        .fold(0.0_f32, f32::max);
    (natural + 22.0).clamp(48.0, ui.available_width() * 0.45)
}

/// One setting row: a label (with optional hint) and its control. On narrow
/// windows the control stacks under the label instead of being squeezed.
pub(crate) fn setting_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: Option<&str>,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    setting_row_layout(ui, label, hint, None, add_control);
}

/// Like [`setting_row`], but with a label column width chosen by the caller
/// (usually [`label_column_width`] over all labels of a card) so a group of
/// rows lines up as one control column.
pub(crate) fn setting_row_aligned(
    ui: &mut egui::Ui,
    label: &str,
    hint: Option<&str>,
    label_width: f32,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    setting_row_layout(ui, label, hint, Some(label_width), add_control);
}

fn setting_row_layout(
    ui: &mut egui::Ui,
    label: &str,
    hint: Option<&str>,
    shared_label_width: Option<f32>,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    if ui.available_width() < STACKED_BELOW_WIDTH {
        ui.label(egui::RichText::new(label).size(13.5).strong());
        if let Some(hint) = hint {
            ui.add(egui::Label::new(egui::RichText::new(hint).size(12.0).weak()).wrap());
        }
        ui.add_space(6.0);
        add_control(ui);
    } else {
        // Rows with a hint keep the control at the top (next to the label
        // line). Rows without one use a fixed 32 pt row so the label, text
        // and controls share one vertical centre line. (`with_layout` with a
        // centre-aligned horizontal layout would stretch the row instead.)
        let has_hint = hint.is_some();
        let row_height = if has_hint { 0.0 } else { 32.0 };
        ui.horizontal_top(|ui| {
            let spacing = ui.spacing().item_spacing.x;
            // Rows without a hint only need the column the label itself takes
            // up (plus a small gap), so the control sits right next to its
            // label instead of floating a third of a card away.
            let label_width = shared_label_width.unwrap_or_else(|| {
                if has_hint {
                    ((ui.available_width() - spacing) * 0.38).clamp(160.0, 330.0)
                } else {
                    (natural_label_width(ui, label) + 22.0).clamp(48.0, ui.available_width() * 0.45)
                }
            });
            let cell_layout = if has_hint {
                egui::Layout::top_down(egui::Align::LEFT)
            } else {
                egui::Layout::left_to_right(egui::Align::Center)
            };
            ui.allocate_ui_with_layout(egui::vec2(label_width, row_height), cell_layout, |ui| {
                ui.set_min_width(label_width);
                ui.set_max_width(label_width);
                ui.label(egui::RichText::new(label).size(13.5).strong());
                if let Some(hint) = hint {
                    ui.add(egui::Label::new(egui::RichText::new(hint).size(12.0).weak()).wrap());
                }
            });
            let control_width = (ui.available_width() - spacing).max(120.0);
            ui.allocate_ui_with_layout(egui::vec2(control_width, row_height), cell_layout, |ui| {
                ui.set_min_width(control_width);
                ui.set_max_width(control_width);
                add_control(ui);
            });
        });
    }
    ui.add_space(14.0);
}

/// A labelled field for two-column cards: the label sits above its control
/// instead of in a separate column. Mirrors the appearance card's layout.
pub(crate) fn setting_column(
    ui: &mut egui::Ui,
    label: &str,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    ui.label(egui::RichText::new(label).size(13.5).strong());
    ui.add_space(10.0);
    add_control(ui);
}

/// A faint full-width rule, used to separate footer chrome from the page.
pub(crate) fn hairline(ui: &mut egui::Ui) {
    let palette = theme::palette(ui.visuals().dark_mode);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(0), palette.bubble_stroke);
}

/// A segmented control with rounded option buttons. Returns the index the
/// user clicked this frame, if any.
pub(crate) fn segmented(
    ui: &mut egui::Ui,
    options: &[(&str, &str)],
    selected: usize,
) -> Option<usize> {
    let mut clicked = None;
    ui.scope(|ui| {
        style_outline_button(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (index, (glyph, label)) in options.iter().enumerate() {
                let is_selected = index == selected;
                let text = if glyph.is_empty() {
                    (*label).to_owned()
                } else {
                    format!("{glyph}  {label}")
                };
                let mut rich = egui::RichText::new(text).size(13.5);
                if is_selected {
                    rich = rich.color(on_accent(ui));
                }
                let mut button = egui::Button::new(rich)
                    .min_size(egui::vec2(92.0, 32.0))
                    .corner_radius(9);
                if is_selected {
                    // The selected option keeps its solid accent fill. An
                    // explicit colour is only needed here because the fill is
                    // explicit too; unselected options take their colours from
                    // the widget visuals and therefore react to hover/focus.
                    button = button.fill(accent(ui)).stroke(egui::Stroke::NONE);
                }
                if ui.add(button).clicked() {
                    clicked = Some(index);
                }
            }
        });
    });
    clicked
}

/// A pill-shaped switch that replaces a bare checkbox for on/off settings.
pub(crate) fn toggle(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(42.0, 24.0), egui::Sense::click());
    if response.clicked() {
        *value = !*value;
    }
    let dark = ui.visuals().dark_mode;
    let animation = ui.ctx().animate_bool_with_time(response.id, *value, 0.12);
    let on_accent = on_accent(ui);
    let hovered = response.hovered() || response.has_focus();
    let track = if *value {
        if hovered {
            hover_accent(ui)
        } else {
            accent(ui)
        }
    } else if hovered {
        switch_hover_fill(dark)
    } else {
        switch_off_fill(dark)
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(12), track);
    let radius = rect.height() * 0.5 - 3.0;
    let x = rect.left() + 3.0 + radius + (rect.width() - 6.0 - radius * 2.0) * animation;
    let knob = if *value {
        on_accent
    } else {
        egui::Color32::WHITE
    };
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), radius, knob);
    if hovered {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            egui::CornerRadius::same(14),
            egui::Stroke::new(1.5, accent(ui)),
            egui::StrokeKind::Outside,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A subtle outlined secondary button used throughout the settings pages.
pub(crate) fn outline_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| {
        style_outline_button(ui);
        ui.add(
            egui::Button::new(egui::RichText::new(label).size(13.0))
                .corner_radius(9)
                .min_size(egui::vec2(0.0, 32.0)),
        )
    })
    .inner
}

/// A filled accent button for the confirming action of a dialog row.
pub(crate) fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| {
        style_primary_button(ui);
        ui.add(
            egui::Button::new(egui::RichText::new(label).size(13.0).strong())
                .corner_radius(9)
                .min_size(egui::vec2(0.0, 32.0)),
        )
    })
    .inner
}

/// A slightly larger filled accent button for a form's main apply action.
pub(crate) fn large_primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| {
        style_primary_button(ui);
        ui.add(
            egui::Button::new(egui::RichText::new(label).size(13.5).strong())
                .corner_radius(9)
                .min_size(egui::vec2(80.0, 36.0)),
        )
    })
    .inner
}

/// A compact text-only link button that fills with the accent on hover.
pub(crate) fn link_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| {
        let accent = accent(ui);
        let pressed = pressed_accent(ui);
        let on_accent = on_accent(ui);
        ui.spacing_mut().button_padding = egui::vec2(6.0, 4.0);
        let widgets = &mut ui.style_mut().visuals.widgets;
        widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        widgets.inactive.bg_stroke = egui::Stroke::NONE;
        widgets.inactive.fg_stroke = egui::Stroke::new(1.0, accent);
        widgets.hovered.weak_bg_fill = accent;
        widgets.hovered.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.fg_stroke = egui::Stroke::new(1.0, on_accent);
        widgets.active.weak_bg_fill = pressed;
        widgets.active.bg_stroke = egui::Stroke::NONE;
        widgets.active.fg_stroke = egui::Stroke::new(1.0, on_accent);
        ui.add(egui::Button::new(egui::RichText::new(label).size(12.0)).corner_radius(6))
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_setting_rows_align_controls_in_the_same_right_column() {
        let mut first: Option<egui::Rect> = None;
        let mut second: Option<egui::Rect> = None;
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 300.0),
            )),
            ..Default::default()
        };
        let _ = context.run(input, |context| {
            egui::CentralPanel::default().show(context, |ui| {
                setting_row(ui, "主题", None, |ui| {
                    first = Some(ui.add(egui::Button::new("浅色")).rect);
                });
                setting_row(ui, "主题", None, |ui| {
                    second = Some(ui.add(egui::Button::new("浅色")).rect);
                });
            });
        });
        let first = first.expect("first row control");
        let second = second.expect("second row control");
        assert!(
            first.left() < 140.0,
            "a short label keeps its control nearby, got {first:?}"
        );
        assert!(
            (first.left() - second.left()).abs() < 0.01,
            "controls of different rows share one column: {first:?} vs {second:?}"
        );
    }

    #[test]
    fn aligned_rows_share_one_column_even_when_labels_differ_in_length() {
        let mut first: Option<egui::Rect> = None;
        let mut second: Option<egui::Rect> = None;
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 300.0),
            )),
            ..Default::default()
        };
        let _ = context.run(input, |context| {
            egui::CentralPanel::default().show(context, |ui| {
                let labels = ["版本", "开源许可证"];
                let label_width = label_column_width(ui, &labels);
                setting_row_aligned(ui, labels[0], None, label_width, |ui| {
                    first = Some(ui.add(egui::Button::new("GitHub")).rect);
                });
                setting_row_aligned(ui, labels[1], None, label_width, |ui| {
                    second = Some(ui.add(egui::Button::new("GitHub")).rect);
                });
            });
        });
        let first = first.expect("first row control");
        let second = second.expect("second row control");
        assert!(
            first.left() >= 22.0,
            "the shared column leaves room for the widest label, got {first:?}"
        );
        assert!(
            (first.left() - second.left()).abs() < 0.01,
            "rows with different labels share one control column: {first:?} vs {second:?}"
        );
    }
}
