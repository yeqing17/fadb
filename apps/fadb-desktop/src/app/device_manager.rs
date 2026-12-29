//! Device-manager window: ADB connection form, wireless debugging helpers,
//! remembered endpoints and the connected-device list.
//!
//! The window only sends backend commands; every slow ADB operation runs in
//! the runtime, keeping the frame loop free.

use eframe::egui::{self, Color32, RichText, Stroke};
use fadb_domain::{AdbEndpoint, BackendCommand, DeviceRecord, DeviceSerial, DeviceState};

use super::FadbApp;
use crate::{
    i18n::{Language, text},
    wireless,
};

/// Bounded geometry for the device-manager window at the current viewport.
///
/// The window is deliberately independent of its previous remembered size:
/// a rectangle saved on a larger monitor must not come back huge on another
/// screen, and it must never cover the connect heading near the top bar.
#[derive(Clone, Copy)]
struct DeviceManagerLayout {
    min_size: egui::Vec2,
    default_size: egui::Vec2,
    max_size: egui::Vec2,
    safe_rect: egui::Rect,
    default_pos: egui::Pos2,
}

fn window_layout(screen: egui::Rect) -> Option<DeviceManagerLayout> {
    // The main window heals a degenerate persisted size on its first frame.
    // Until that viewport command lands, `content_rect` can still be the
    // tiny restored rectangle, and egui would remember this window against
    // that screen. Wait for the healed viewport before showing it at all.
    if screen.width() < crate::MIN_WINDOW_SIZE.x || screen.height() < crate::MIN_WINDOW_SIZE.y {
        return None;
    }
    let max_size = egui::vec2(
        (screen.width() - 48.0).clamp(360.0, 820.0),
        (screen.height() - 96.0).clamp(300.0, 620.0),
    );
    let min_size = egui::vec2(520.0_f32.min(max_size.x), 340.0_f32.min(max_size.y));
    let default_size = egui::vec2(760.0_f32.min(max_size.x), 520.0_f32.min(max_size.y));
    // Leave the title bar's strip free so the window never hides the connect
    // heading behind the window chrome. `default_pos` only positions a fresh
    // window; `constrain_to` pulls a remembered one back into this rect.
    let safe_rect = egui::Rect::from_min_max(
        egui::pos2(screen.left() + 12.0, screen.top() + 46.0),
        egui::pos2(screen.right() - 12.0, screen.bottom() - 12.0),
    );
    let default_pos = egui::pos2(
        screen.center().x - default_size.x * 0.5,
        safe_rect.top() + (safe_rect.height() - default_size.y) * 0.32,
    );
    Some(DeviceManagerLayout {
        min_size,
        default_size,
        max_size,
        safe_rect,
        default_pos,
    })
}

#[allow(clippy::too_many_lines)]
pub(super) fn show(app: &mut FadbApp, context: &egui::Context) {
    let mut open = app.windows.devices;
    // Keep this window on a stable area id and inside the workspace. Bounds
    // are also applied to a remembered size, so an old oversized rectangle
    // (for example from a larger monitor or a different display scale) cannot
    // cover the top bar and the connection form again.
    let Some(layout) = window_layout(context.content_rect()) else {
        context.request_repaint();
        return;
    };
    let DeviceManagerLayout {
        min_size,
        default_size,
        max_size,
        safe_rect,
        default_pos,
    } = layout;
    egui::Window::new(text(app.language, "device_manager"))
            .id(egui::Id::new("fadb-device-manager"))
            .open(&mut open)
            .default_size(default_size)
            .default_pos(default_pos)
            .min_size(min_size)
            .max_size(max_size)
            .constrain_to(safe_rect)
            // The window scrolls as a whole: with several devices, wireless
            // discovery results and remembered endpoints the content easily
            // outgrows a phone-sized window.
            .vscroll(true)
            .show(context, |ui| {
                ui.heading(text(app.language, "connect_android"));
                ui.horizontal(|ui| {
                    ui.label(text(app.language, "ip_host"));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.endpoint_host)
                            .desired_width(220.0)
                            .hint_text("192.168.1.20"),
                    );
                    ui.label(text(app.language, "port"));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.endpoint_port)
                            .desired_width(80.0)
                            .hint_text("5555"),
                    );
                    let connecting = app.connecting_endpoint.is_some();
                    if ui
                        .add_enabled(
                            !connecting,
                            egui::Button::new(text(app.language, "connect")),
                        )
                        .clicked()
                    {
                        match app.endpoint_from_inputs() {
                            Ok(endpoint) => app.connect_endpoint(endpoint),
                            Err(error) => app.last_error = Some(error),
                        }
                    }
                });
                if let Some(endpoint) = &app.connecting_endpoint {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("{} {endpoint}…", text(app.language, "connecting")));
                    });
                }
                // Wireless debugging: pairing, tcpip mode, mDNS discovery.
                let selected_serial = app.snapshot.selected.clone();
                let (wireless_commands, wireless_connect) = wireless::show(
                    ui,
                    app.language,
                    &mut app.wireless,
                    selected_serial.as_ref(),
                );
                for command in wireless_commands {
                    app.send(command);
                }
                if let Some(endpoint) = wireless_connect {
                    app.connect_endpoint(endpoint);
                }
                if !app.recent_endpoints.is_empty() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(text(app.language, "recent_network_devices"));
                        ui.label(
                            RichText::new(text(app.language, "recent_endpoint_hint"))
                                .small()
                                .weak(),
                        );
                    });
                    let recent = app.recent_endpoints.clone();
                    for known in recent {
                        ui.horizontal(|ui| {
                            ui.label(known.endpoint.to_string());
                            if ui
                                .add_enabled(
                                    app.connecting_endpoint.is_none(),
                                    egui::Button::new(text(app.language, "connect")),
                                )
                                .clicked()
                            {
                                app.connect_endpoint(known.endpoint.clone());
                            }
                            let toggle = if known.pinned {
                                text(app.language, "endpoint_unkeep")
                            } else {
                                text(app.language, "endpoint_keep")
                            };
                            if ui
                                .add(egui::Button::new(toggle).selected(known.pinned))
                                .on_hover_text(text(app.language, "endpoint_keep_hint"))
                                .clicked()
                                && let Some(entry) = app
                                    .recent_endpoints
                                    .iter_mut()
                                    .find(|entry| entry.endpoint == known.endpoint)
                            {
                                entry.pinned = !entry.pinned;
                            }
                            if ui.button(text(app.language, "forget")).clicked() {
                                app.recent_endpoints
                                    .retain(|entry| entry.endpoint != known.endpoint);
                            }
                        });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.heading(text(app.language, "connected_devices"));
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button(text(app.language, "refresh")).clicked() {
                                app.send(BackendCommand::RefreshDevices);
                                if let Some(target) =
                                    app.selected_record().map(DeviceRecord::target)
                                {
                                    app.send(BackendCommand::LoadOverview(target));
                                }
                            }
                        },
                    );
                });
                ui.label(
                    RichText::new(text(app.language, "devices_auto_refresh"))
                        .small()
                        .weak(),
                );
                ui.add_space(4.0);
                if app.snapshot.devices.is_empty() {
                    ui.label(text(app.language, "no_device"));
                } else {
                    let devices = app.snapshot.devices.clone();
                    let selected = app.snapshot.selected.clone();
                    let mut select = None;
                    let mut disconnect = None;
                    for record in &devices {
                        let is_selected =
                            selected.as_ref() == Some(&record.descriptor.serial);
                        match device_row(ui, app.language, record, is_selected) {
                            Some(DeviceRowAction::Select(serial)) => select = Some(serial),
                            Some(DeviceRowAction::Disconnect(endpoint)) => {
                                disconnect = Some(endpoint);
                            }
                            None => {}
                        }
                    }
                    if let Some(serial) = select {
                        app.send(BackendCommand::SelectDevice(Some(serial)));
                    }
                    if let Some(endpoint) = disconnect {
                        app.send(BackendCommand::DisconnectDevice(endpoint));
                    }
                }
            });
    app.windows.devices = open;
}

/// What clicking part of a device row asked for.
enum DeviceRowAction {
    Select(DeviceSerial),
    Disconnect(AdbEndpoint),
}

/// One device row in the manager.
///
/// The entire card is one click target, so switching devices needs no aiming
/// at a small button; the active connection is filled with the selection
/// color and labelled. Action buttons are added after the row's own
/// interaction, which is what lets their click win over the card click.
fn device_row(
    ui: &mut egui::Ui,
    language: Language,
    record: &DeviceRecord,
    selected: bool,
) -> Option<DeviceRowAction> {
    const ROW_HEIGHT: f32 = 64.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 8.0, fill);
    if selected {
        painter.rect_stroke(
            rect,
            8.0,
            Stroke::new(1.0, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside,
        );
    }

    let mut action = None;
    let (state_label, state_color) = device_state_style(language, record.descriptor.state);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(10.0, 6.0)))
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").size(10.0).color(state_color));
                ui.label(RichText::new(record.descriptor.display_name()).strong());
                ui.label(RichText::new(state_label).small().color(state_color));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Network devices (serial is host:port) get a disconnect
                    // button; USB serials cannot be disconnected.
                    if let Some(endpoint) = network_endpoint(record)
                        && ui.button(text(language, "disconnect")).clicked()
                    {
                        action = Some(DeviceRowAction::Disconnect(endpoint));
                    }
                    if selected {
                        ui.label(RichText::new(text(language, "selected")).small().weak());
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(record.descriptor.serial.as_str())
                        .monospace()
                        .small()
                        .weak(),
                );
                if let Some(product) = record.descriptor.product.as_deref() {
                    ui.label(RichText::new("·").small().weak());
                    ui.label(RichText::new(product).small().weak());
                }
            });
        },
    );

    if response.clicked() && action.is_none() && !selected {
        action = Some(DeviceRowAction::Select(record.descriptor.serial.clone()));
    }
    action
}

/// Localized label plus status color for one device state.
pub(super) fn device_state_style(
    language: Language,
    state: DeviceState,
) -> (&'static str, Color32) {
    match state {
        DeviceState::Online => (text(language, "state_online"), Color32::LIGHT_GREEN),
        DeviceState::Offline => (text(language, "state_offline"), Color32::GRAY),
        DeviceState::Unauthorized => (
            text(language, "state_unauthorized"),
            Color32::from_rgb(245, 158, 11),
        ),
        DeviceState::Unknown => (text(language, "state_unknown"), Color32::GRAY),
    }
}

/// The adb endpoint behind a network serial (`host:port`), `None` for USB.
fn network_endpoint(record: &DeviceRecord) -> Option<AdbEndpoint> {
    record
        .descriptor
        .serial
        .as_str()
        .rsplit_once(':')
        .and_then(|(host, port)| AdbEndpoint::parse_target(host, port))
}

#[cfg(test)]
mod tests {
    use super::window_layout;
    use eframe::egui;

    fn screen(width: f32, height: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))
    }

    #[test]
    fn tiny_unhealed_viewport_skips_the_device_window_until_the_next_frame() {
        assert!(window_layout(screen(160.0, 64.0)).is_none());
        assert!(window_layout(screen(1180.0, 760.0)).is_some());
    }

    #[test]
    fn two_k_screen_keeps_device_window_compact_and_below_the_heading() {
        let layout = window_layout(screen(2560.0, 1440.0)).unwrap();
        assert_eq!(layout.default_size, egui::vec2(760.0, 520.0));
        assert_eq!(layout.max_size, egui::vec2(820.0, 620.0));
        assert!(layout.default_pos.y >= 46.0);
        assert!(layout.default_pos.y + layout.default_size.y < 1440.0 - 12.0);
        assert!(layout.default_pos.x >= 12.0);
        assert!(layout.default_pos.x + layout.default_size.x <= 2560.0 - 12.0);
    }

    #[test]
    fn smaller_screen_clamps_bounds_into_the_safe_area() {
        let layout = window_layout(screen(1000.0, 720.0)).unwrap();
        assert!(layout.max_size.x <= 820.0 && layout.max_size.y <= 620.0);
        assert!(layout.max_size.x <= layout.safe_rect.width());
        assert!(layout.max_size.y <= layout.safe_rect.height());
        assert!(layout.default_pos.y >= layout.safe_rect.top());
    }

    #[test]
    fn two_k_at_two_hundred_percent_uses_logical_points_without_covering_the_heading() {
        // A 2560x1440 display at 200% scaling reports 1280x720 *points* to
        // egui. The window must stay compact in that logical viewport instead
        // of being sized for the raw physical resolution.
        let layout = window_layout(screen(1280.0, 720.0)).unwrap();
        assert_eq!(layout.default_size, egui::vec2(760.0, 520.0));
        assert_eq!(layout.max_size, egui::vec2(820.0, 620.0));
        assert!(layout.default_pos.x >= layout.safe_rect.left());
        let expected_y = layout.safe_rect.top() + (layout.safe_rect.height() - 520.0) * 0.32;
        assert!((layout.default_pos.y - expected_y).abs() < 0.01);
        assert!(layout.default_pos.y >= 46.0);
        // Leave room for egui's title bar and the bottom safe margin.
        assert!(layout.default_pos.y + layout.default_size.y + 40.0 <= 720.0 - 12.0);
        assert!(layout.max_size.y <= layout.safe_rect.height());
    }
}
