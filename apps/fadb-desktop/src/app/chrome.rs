//! Window chrome: top bar, brand block, sidebar navigation, caption buttons
//! and the application logo.

use eframe::egui::{self, Color32, RichText};
use fadb_domain::{BackendCommand, DeviceRecord};

use super::{
    BRAND_DROP_PT, COLLAPSED_NAVIGATION_WIDTH, FadbApp, NAVIGATION_WIDTH, Panel, SLOGAN,
    SLOGAN_HOVER_SECONDS, TOP_BAR_MARGIN_X, device_state_style, seam_direction,
};
use crate::i18n::text;

pub(super) fn top_bar_controls(app: &mut FadbApp, ui: &mut egui::Ui, context: &egui::Context) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Window controls, rightmost first. The close button turns
        // Windows-style red on hover.
        let bar_height = ui.available_height().max(18.0);
        // Glyphs stay out of the Dingbats block (✕/❐ render as tofu with
        // the bundled fonts); × and ▣ exist in both Ubuntu Light and the
        // CJK fallback font.
        if close_button(ui, text(app.language, "win_close"), bar_height).clicked() {
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
        let (restore_label, restore_tip) = if maximized {
            ("▣", text(app.language, "win_restore"))
        } else {
            ("□", text(app.language, "win_maximize"))
        };
        if caption_button(ui, restore_label, restore_tip, bar_height).clicked() {
            context.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        if caption_button(ui, "—", text(app.language, "win_minimize"), bar_height).clicked() {
            context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        ui.add_space(6.0);

        // Settings live in their own window (theme, language, ADB info,
        // about) behind one gear button. A pulsing green dot on the gear is
        // the persistent sign that a background check found a newer release;
        // it stays until the app restarts into the update.
        let settings_button = ui.add(
            egui::Button::new(egui::RichText::new("⚙").size(14.0)).selected(app.windows.settings),
        );
        if app.update_state.has_available_update() {
            paint_update_indicator(ui, context, settings_button.rect);
        }
        if settings_button
            .on_hover_text(text(app.language, "settings"))
            .clicked()
        {
            app.windows.settings = !app.windows.settings;
        }

        // Quick light/dark switch right next to the settings button. The icon
        // is painted instead of using a font glyph so it never falls back to
        // tofu with the bundled fonts.
        let light_tip = text(app.language, "switch_to_light");
        let dark_tip = text(app.language, "switch_to_dark");
        let tip = if app.dark_mode { light_tip } else { dark_tip };
        if theme_toggle_button(ui, app.dark_mode)
            .on_hover_text(tip)
            .clicked()
        {
            app.dark_mode = !app.dark_mode;
            let preference = if app.dark_mode {
                egui::ThemePreference::Dark
            } else {
                egui::ThemePreference::Light
            };
            context.set_theme(preference);
        }

        // The assistant is a secondary capability, not a headline feature:
        // keep it as an icon-only toggle beside the theme switch instead of
        // a text entry competing with the main navigation.
        let assistant_tip = text(app.language, "assistant");
        if assistant_toggle_button(ui, app.assistant_open)
            .on_hover_text(assistant_tip)
            .clicked()
        {
            app.assistant_open = !app.assistant_open;
        }
    });
}

/// Draws the softly pulsing green "update available" dot on the settings gear.
/// The alpha breathes between 150 and 250 and the halo follows it; a short
/// repaint timer keeps the animation ticking only while an update is waiting.
// The input time is a small monotonic duration and the alpha is clamped to
// 0..=255 before casting, so neither cast can lose data here.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn paint_update_indicator(ui: &egui::Ui, context: &egui::Context, anchor: egui::Rect) {
    let seconds = context.input(|input| input.time) as f32;
    let pulse = 0.5 + 0.5 * (seconds * 4.2).sin();
    let alpha = (150.0 + 100.0 * pulse).round() as u8;
    let halo_alpha = (f32::from(alpha) * 0.28).round() as u8;
    let green = Color32::from_rgb(52, 211, 110);
    let center = egui::pos2(anchor.right() - 1.0, anchor.top() + 1.0);
    ui.painter().circle_filled(
        center,
        6.5,
        Color32::from_rgba_unmultiplied(green.r(), green.g(), green.b(), halo_alpha),
    );
    ui.painter().circle_filled(
        center,
        3.3,
        Color32::from_rgba_unmultiplied(green.r(), green.g(), green.b(), alpha),
    );
    context.request_repaint_after(std::time::Duration::from_millis(80));
}

/// A small toolbar button showing a sun while the dark theme is active (click
/// to switch to light) and a moon while the light theme is active.
fn theme_toggle_button(ui: &mut egui::Ui, dark_mode: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(6),
            ui.visuals().widgets.hovered.weak_bg_fill,
        );
    }
    let color = ui.visuals().text_color();
    let center = rect.center();
    if dark_mode {
        // Sun: a filled disc surrounded by eight short rays.
        ui.painter().circle_filled(center, 3.4, color);
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        let directions = [
            egui::vec2(1.0, 0.0),
            egui::vec2(diagonal, diagonal),
            egui::vec2(0.0, 1.0),
            egui::vec2(-diagonal, diagonal),
            egui::vec2(-1.0, 0.0),
            egui::vec2(-diagonal, -diagonal),
            egui::vec2(0.0, -1.0),
            egui::vec2(diagonal, -diagonal),
        ];
        for direction in directions {
            ui.painter().line_segment(
                [center + direction * 5.2, center + direction * 7.2],
                egui::Stroke::new(1.4, color),
            );
        }
    } else {
        // Crescent: a disc with the background cutting a bite out of it.
        ui.painter().circle_filled(center, 5.6, color);
        ui.painter()
            .circle_filled(center + egui::vec2(3.2, -2.4), 4.6, ui.visuals().panel_fill);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small toolbar button with a hand-painted robot head. Sitting beside the
/// theme switch keeps the secondary AI assistant out of the main text
/// navigation. The icon is painted so it never depends on an emoji font.
fn assistant_toggle_button(ui: &mut egui::Ui, open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
    let visuals = ui.visuals();
    if open {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(6), visuals.selection.bg_fill);
    } else if response.hovered() {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(6),
            visuals.widgets.hovered.weak_bg_fill,
        );
    }
    let color = if open {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    let center = rect.center();
    let stroke = egui::Stroke::new(1.25, color);
    // Head, ears, antenna, eyes and mouth, drawn on a 16px grid.
    let head = egui::Rect::from_center_size(center + egui::vec2(0.0, 1.4), egui::vec2(13.6, 9.6));
    ui.painter().rect_stroke(
        head,
        egui::CornerRadius::same(3),
        stroke,
        egui::StrokeKind::Inside,
    );
    for side in [-1.0_f32, 1.0_f32] {
        ui.painter().line_segment(
            [
                egui::pos2(center.x + side * 6.8, center.y + 1.6),
                egui::pos2(center.x + side * 8.0, center.y + 1.6),
            ],
            stroke,
        );
        ui.painter().circle_filled(
            egui::pos2(center.x + side * 2.7, center.y + 0.4),
            1.1,
            color,
        );
    }
    ui.painter().line_segment(
        [
            egui::pos2(center.x, center.y - 3.4),
            egui::pos2(center.x, center.y - 5.8),
        ],
        stroke,
    );
    ui.painter()
        .circle_filled(egui::pos2(center.x, center.y - 6.5), 1.05, color);
    ui.painter().line_segment(
        [
            egui::pos2(center.x - 1.9, center.y + 3.2),
            egui::pos2(center.x + 1.9, center.y + 3.2),
        ],
        stroke,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn top_bar(app: &mut FadbApp, context: &egui::Context) {
    egui::TopBottomPanel::top("top-bar").show(context, |ui| {
        // Register the drag zone first so the interactive widgets added
        // below it win the hit-test and stay clickable.
        let title_bar = ui.interact(
            ui.max_rect(),
            ui.id().with("title-bar-drag"),
            egui::Sense::drag(),
        );
        // Edge seams win over the title-bar drag: dragging the top edge or
        // the top corners should resize the window, not move it.
        if title_bar.drag_started() && seam_direction(ui.ctx()).is_none() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if title_bar.double_clicked() {
            let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }

        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(TOP_BAR_MARGIN_X, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Spend exactly NAVIGATION_WIDTH before the selector:
                    // the navigation panel's right edge sits that far from
                    // the window's left, minus the margin already spent by
                    // this frame, so the selector continues the boundary
                    // the sidebar draws below. Read the cursor (which
                    // already carries the trailing item spacing after the
                    // brand) rather than min_rect, which does not.
                    let content_left = ui.max_rect().left();
                    brand_with_slogan(app, ui);
                    let spent = ui.cursor().left() - content_left;
                    ui.add_space((NAVIGATION_WIDTH - f32::from(TOP_BAR_MARGIN_X) - spent).max(0.0));

                    let selected_text = app.selected_record().map_or_else(
                        || text(app.language, "select_device").to_owned(),
                        |record| {
                            format!(
                                "{} ({})",
                                record.descriptor.display_name(),
                                record.descriptor.serial
                            )
                        },
                    );

                    // Reserve the combo's layout space first, then draw
                    // it inside a scope lifted to the same baseline as
                    // the plain buttons: egui places allocate children at
                    // the cursor while buttons center in the row height,
                    // a fixed 1.7pt mismatch at this font size.
                    let (combo_space, _) =
                        ui.allocate_exact_size(egui::vec2(280.0, 25.0), egui::Sense::hover());
                    let combo_rect = combo_space.translate(egui::vec2(0.0, -1.7));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(combo_rect), |ui| {
                        egui::ComboBox::from_id_salt("device-selector")
                            .selected_text(selected_text)
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        app.snapshot.selected.is_none(),
                                        text(app.language, "select_device"),
                                    )
                                    .clicked()
                                {
                                    app.send(BackendCommand::SelectDevice(None));
                                }
                                let devices = app.snapshot.devices.clone();
                                for record in devices {
                                    let serial = record.descriptor.serial.clone();
                                    let is_selected =
                                        app.snapshot.selected.as_ref() == Some(&serial);
                                    let (state_label, _) =
                                        device_state_style(app.language, record.descriptor.state);
                                    let label = format!(
                                        "{} · {state_label} · {serial}",
                                        record.descriptor.display_name()
                                    );
                                    if ui.selectable_label(is_selected, label).clicked() {
                                        app.send(BackendCommand::SelectDevice(Some(serial)));
                                    }
                                }
                            });
                    });
                    let refresh_response = ui.button(text(app.language, "refresh"));
                    if refresh_response.clicked() {
                        app.send(BackendCommand::RefreshDevices);
                        if let Some(target) = app.selected_record().map(DeviceRecord::target) {
                            app.send(BackendCommand::LoadOverview(target));
                        }
                    }
                    // Toggle buttons: a second click closes the window
                    // again, and the highlighted state mirrors it.
                    window_toggle_button(
                        ui,
                        text(app.language, "device_manager"),
                        &mut app.windows.devices,
                    );

                    ui.add_space(10.0);
                    top_bar_controls(app, ui, context);
                });
            });
    });
}

pub(super) fn brand_with_slogan(app: &mut FadbApp, ui: &mut egui::Ui) {
    // Latin-only brand family registered in `theme::set_fonts`; see the
    // note there for why the wordmark avoids the CJK primary font.
    let font_id = egui::FontId::new(20.0, egui::FontFamily::Name("fadb-brand".into()));
    let text_width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap("Fadb".to_owned(), font_id.clone(), Color32::WHITE)
            .size()
            .x
    });
    // Reserve the whole brand footprint, then draw it inside a scope
    // dropped by `BRAND_DROP_PT` so its bottom edge lines up with the
    // device selector's box beside it.
    let spacing = ui.spacing().item_spacing.x;
    let (brand_space, _) = ui.allocate_exact_size(
        egui::vec2(22.0 + spacing + text_width, 25.0),
        egui::Sense::hover(),
    );
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(brand_space.translate(egui::vec2(0.0, BRAND_DROP_PT))),
        |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                brand_contents(app, ui);
            });
        },
    );
}

pub(super) fn brand_contents(app: &mut FadbApp, ui: &mut egui::Ui) {
    let logo_response = logo(ui, 22.0);
    // Pure geometry: widget hover can be swallowed by the title-bar drag
    // zone registered over this area, a rect test cannot. Wall-clock
    // timing, because egui's smoothed frame delta under-counts when the
    // app wakes up from an idle state.
    if ui.rect_contains_pointer(logo_response.rect) {
        let hovering_since = app
            .logo_hover_started
            .get_or_insert(std::time::Instant::now());
        let elapsed = hovering_since.elapsed().as_secs_f32();
        if elapsed <= SLOGAN_HOVER_SECONDS {
            // The idle app does not repaint, so the hover state would
            // never be re-evaluated without asking for frames explicitly.
            // Once the slogan is up the polling stops: any pointer
            // movement wakes the loop on its own, so hovering costs
            // nothing beyond the first second and a half.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        if elapsed > SLOGAN_HOVER_SECONDS {
            egui::containers::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                ui.id().with("logo-slogan"),
                logo_response.rect,
            )
            .show(|ui| {
                ui.label(RichText::new(SLOGAN).weak());
            });
        }
    } else {
        app.logo_hover_started = None;
    }
    // Not selectable: selectable text would swallow the drag and turn
    // window-moves into text selections. The wordmark draws from the
    // Latin-only brand family registered in `theme::set_fonts` and is
    // centered inside the logo's exact height, so the glyphs line up with
    // the tile optically.
    let font_id = egui::FontId::new(20.0, egui::FontFamily::Name("fadb-brand".into()));
    let text_width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap("Fadb".to_owned(), font_id.clone(), Color32::WHITE)
            .size()
            .x
    });
    // 25pt, not the logo's 22: egui centers horizontal-row items against
    // the row height *at the moment they are added*, so the first item
    // must already establish the row's final height or later, taller
    // items drift below it.
    ui.allocate_ui(egui::vec2(text_width, 25.0), |ui| {
        ui.with_layout(
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new("Fadb").strong().font(font_id))
                        .selectable(false),
                );
            },
        );
    });
}

pub(super) fn side_bar(app: &mut FadbApp, context: &egui::Context) {
    let collapsed = app.navigation_collapsed;
    let mut panel = egui::SidePanel::left("navigation");
    if collapsed {
        panel = panel.exact_width(COLLAPSED_NAVIGATION_WIDTH);
    } else {
        // Fixed design width: neither draggable nor remembered, the rail
        // is either this size or the collapsed icon strip.
        panel = panel.exact_width(NAVIGATION_WIDTH);
    }
    // The built-in separator draws a hover-bright line and a resize
    // cursor; the rail is not resizable, so the line only misleads.
    panel = panel.show_separator_line(false);
    panel.show(context, |ui| {
        let margin = if collapsed { 4 } else { 8 };
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(margin, 10))
            .show(ui, |ui| {
                let toggle = if collapsed { "»" } else { "«" };
                let toggle_tip = if collapsed {
                    text(app.language, "navigation_expand")
                } else {
                    text(app.language, "navigation_collapse")
                };
                if ui
                    .add_sized(
                        [ui.available_width(), 24.0],
                        egui::Button::new(RichText::new(toggle).size(12.0)),
                    )
                    .on_hover_text(toggle_tip)
                    .clicked()
                {
                    app.navigation_collapsed = !collapsed;
                }
                ui.add_space(4.0);
                for panel_kind in Panel::ALL {
                    let selected = app.active_panel == panel_kind;
                    if collapsed {
                        // Icon-only rail: the tooltip carries the name.
                        let response = ui
                            .add_sized(
                                [ui.available_width(), 32.0],
                                egui::Button::new(RichText::new(panel_kind.icon()).size(15.0))
                                    .selected(selected),
                            )
                            .on_hover_text(text(app.language, panel_kind.key()));
                        if response.clicked() {
                            app.active_panel = panel_kind;
                        }
                    } else {
                        let label = RichText::new(text(app.language, panel_kind.key())).size(13.5);
                        if ui
                            .add_sized(
                                [ui.available_width(), 28.0],
                                egui::Button::new(label).selected(selected),
                            )
                            .clicked()
                        {
                            app.active_panel = panel_kind;
                        }
                    }
                }
            });
    });
}

fn caption_button(
    ui: &mut egui::Ui,
    label: &str,
    tooltip: &str,
    bar_height: f32,
) -> egui::Response {
    ui.add_sized(
        [bar_height * 1.6, bar_height],
        egui::Button::new(RichText::new(label).size(13.0)),
    )
    .on_hover_text(tooltip)
}

fn window_toggle_button(ui: &mut egui::Ui, label: &str, open: &mut bool) {
    if ui.add(egui::Button::new(label).selected(*open)).clicked() {
        *open = !*open;
    }
}

fn close_button(ui: &mut egui::Ui, tooltip: &str, bar_height: f32) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.style_mut().visuals.widgets;
        widgets.hovered.weak_bg_fill = Color32::from_rgb(196, 44, 52);
        widgets.hovered.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.fg_stroke = egui::Stroke::new(1.0, Color32::WHITE);
        widgets.active.weak_bg_fill = Color32::from_rgb(224, 54, 62);
        widgets.active.bg_stroke = egui::Stroke::NONE;
        ui.add_sized(
            [bar_height * 1.6, bar_height],
            egui::Button::new(RichText::new("×").size(13.0)),
        )
        .on_hover_text(tooltip)
    })
    .inner
}

pub(crate) fn logo(ui: &mut egui::Ui, size: f32) -> egui::Response {
    let texture = logo_texture(ui.ctx());
    ui.add(
        egui::Image::from_texture(&texture)
            .max_size(egui::vec2(size, size))
            .corner_radius(size * 0.22),
    )
}

fn logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let logo_id = egui::Id::new("fadb-logo");
    if let Some(handle) = ctx.data_mut(|cache| cache.get_temp::<egui::TextureHandle>(logo_id)) {
        return handle;
    }
    let img = image::load_from_memory(include_bytes!("../../assets/icon-64.png"))
        .expect("embedded logo is a valid PNG")
        .to_rgba8();
    let [width, height] = [img.width() as usize, img.height() as usize];
    let handle = ctx.load_texture(
        "fadb-logo",
        egui::ColorImage::from_rgba_unmultiplied([width, height], img.as_raw()),
        egui::TextureOptions::default(),
    );
    ctx.data_mut(|cache| cache.insert_temp(logo_id, handle.clone()));
    handle
}
