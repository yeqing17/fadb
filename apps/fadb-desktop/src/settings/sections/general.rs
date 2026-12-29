//! "General" settings page: appearance, startup behaviour and updates.

use eframe::egui;

use crate::{
    app::UpdateStatus,
    i18n::{Language, text},
    settings::{STACKED_BELOW_WIDTH, SettingsAction, SettingsView, components},
    theme,
};

#[allow(clippy::too_many_lines)]
pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();

    components::card(
        ui,
        "🎨",
        text(language, "settings.section.appearance"),
        |ui| {
            if ui.available_width() < STACKED_BELOW_WIDTH {
                appearance_theme(ui, language, view);
                ui.add_space(20.0);
                appearance_language(ui, language, view);
            } else {
                let total = ui.available_width();
                let gap = 26.0;
                let divider = 1.0;
                let usable = (total - gap * 2.0 - divider).max(0.0);
                let left_width = (usable * 0.54).floor();
                let right_width = (usable - left_width).max(0.0);
                let palette = theme::palette(ui.visuals().dark_mode);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_width, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_min_width(left_width);
                            ui.set_max_width(left_width);
                            appearance_theme(ui, language, view);
                        },
                    );
                    ui.add_space(gap);
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(divider, 86.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        rect,
                        egui::CornerRadius::same(0),
                        palette.bubble_stroke,
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_width, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_min_width(right_width);
                            ui.set_max_width(right_width);
                            appearance_language(ui, language, view);
                        },
                    );
                });
            }
        },
    );
    ui.add_space(16.0);

    components::card(
        ui,
        "🚀",
        text(language, "settings.section.startup"),
        |ui| {
            components::setting_row(
                ui,
                text(language, "settings.auto_check_updates"),
                Some(text(language, "settings.auto_check_updates_hint")),
                |ui| {
                    components::toggle(ui, &mut *view.auto_check);
                },
            );
        },
    );
    ui.add_space(16.0);

    components::card(ui, "🔄", text(language, "settings.section.update"), |ui| {
        components::setting_row(ui, text(language, "settings.current_version"), None, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                ui.label(
                    egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .size(13.5)
                        .strong(),
                );
                let busy = matches!(
                    view.update_status,
                    UpdateStatus::Downloading { .. } | UpdateStatus::Downloaded
                );
                let check = ui
                    .add_enabled_ui(!busy, |ui| {
                        components::outline_button(
                            ui,
                            &format!("⟳  {}", text(language, "settings.check_updates")),
                        )
                    })
                    .inner;
                if check.clicked() {
                    actions.push(SettingsAction::CheckForUpdates);
                }
                update_status_cell(ui, language, view.update_status, &mut actions);
            });
        });
    });

    actions
}

fn appearance_theme(ui: &mut egui::Ui, language: Language, view: &mut SettingsView<'_>) {
    components::setting_column(ui, text(language, "theme"), |ui| {
        let options = [
            ("☀", text(language, "light")),
            ("🌙", text(language, "dark")),
        ];
        let selected = usize::from(*view.dark_mode);
        if let Some(clicked) = components::segmented(ui, &options, selected) {
            let dark = clicked == 1;
            if dark != *view.dark_mode {
                *view.dark_mode = dark;
                ui.ctx().set_theme(if dark {
                    egui::ThemePreference::Dark
                } else {
                    egui::ThemePreference::Light
                });
            }
        }
    });
}

fn appearance_language(ui: &mut egui::Ui, language: Language, view: &mut SettingsView<'_>) {
    components::setting_column(ui, text(language, "language"), |ui| {
        let selected = if *view.language == Language::English {
            "English"
        } else {
            "简体中文"
        };
        components::with_outline_button_style(ui, |ui| {
            egui::ComboBox::from_id_salt("settings-language-select")
                .width(196.0)
                .selected_text(egui::RichText::new(format!("🌐    {selected}")).size(13.5))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut *view.language, Language::Chinese, "简体中文");
                    ui.selectable_value(&mut *view.language, Language::English, "English");
                });
        });
    });
}

/// Mirrors the old settings-window update row, but reports clicks as actions
/// instead of touching the runtime or the stored update status directly.
#[allow(clippy::cast_precision_loss)]
fn update_status_cell(
    ui: &mut egui::Ui,
    language: Language,
    status: &UpdateStatus,
    actions: &mut Vec<SettingsAction>,
) {
    match status {
        UpdateStatus::Idle => {
            ui.label(
                egui::RichText::new(text(language, "settings.update.idle"))
                    .size(12.5)
                    .weak(),
            );
        }
        UpdateStatus::Checking => {
            ui.label(egui::RichText::new(text(language, "update.checking")).size(13.0));
        }
        UpdateStatus::UpToDate => {
            ui.label(
                egui::RichText::new(format!("✔  {}", text(language, "update.up_to_date")))
                    .size(13.0)
                    .color(success_color(ui.visuals().dark_mode)),
            );
        }
        UpdateStatus::Available(info) => {
            ui.label(format!(
                "{} v{}",
                text(language, "update.available"),
                info.version
            ));
            ui.horizontal_wrapped(|ui| {
                if info.asset_url.is_some()
                    && components::outline_button(ui, text(language, "update.download")).clicked()
                {
                    actions.push(SettingsAction::DownloadUpdate(info.clone()));
                }
                if components::outline_button(ui, text(language, "update.open_releases")).clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(info.url.clone()));
                }
            });
        }
        UpdateStatus::Downloading {
            info,
            received,
            total,
        } => {
            let (value, indeterminate) = match total {
                Some(total) if *total > 0 => {
                    ((*received as f32 / *total as f32).clamp(0.0, 1.0), false)
                }
                _ => (0.0, true),
            };
            ui.add(
                egui::ProgressBar::new(value)
                    .animate(indeterminate)
                    .desired_width(160.0),
            );
            if components::outline_button(ui, text(language, "update.cancel_download")).clicked() {
                actions.push(SettingsAction::CancelUpdateDownload(info.clone()));
            }
        }
        UpdateStatus::Downloaded => {
            if components::primary_button(ui, text(language, "update.restart")).clicked() {
                actions.push(SettingsAction::RestartToUpdate);
            }
        }
        UpdateStatus::Failed {
            message_key,
            detail,
            hint_key,
        } => {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(format!("{} ({detail})", text(language, message_key)))
                        .size(12.5)
                        .color(ui.visuals().error_fg_color),
                );
                ui.label(
                    egui::RichText::new(text(language, hint_key))
                        .size(11.5)
                        .weak(),
                );
            });
        }
    }
}

fn success_color(dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        egui::Color32::from_rgb(74, 222, 128)
    } else {
        egui::Color32::from_rgb(22, 163, 74)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        panels::files::FileSizeUnit,
        settings::{self, SettingsAction, SettingsPanelState},
    };
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

    /// Counts accent-filled rectangles painted by a frame. The update button
    /// only gains one while hovered, so a rising count proves that a pointer
    /// position actually reached the button.
    fn accent_rectangles(output: &egui::FullOutput, accent: egui::Color32) -> usize {
        output
            .shapes
            .iter()
            .filter(|clipped| {
                matches!(
                    &clipped.shape,
                    egui::Shape::Rect(rect) if rect.fill == accent
                )
            })
            .count()
    }

    /// Returns the painted text and its vertical centre for each wanted label.
    fn painted_text_centres(output: &egui::FullOutput, expected: &[String]) -> Vec<(String, f32)> {
        let mut centres = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(text_shape) = &clipped.shape {
                let painted = text_shape.galley.text();
                if expected.iter().any(|want| want == painted) {
                    centres.push((
                        painted.to_owned(),
                        text_shape.pos.y + text_shape.galley.size().y * 0.5,
                    ));
                }
            }
        }
        centres
    }

    #[test]
    fn update_check_button_is_hovered_and_clickable() {
        let context = egui::Context::default();
        context.set_theme(egui::ThemePreference::Dark);
        let mut state = SettingsPanelState::default();
        let mut language = Language::Chinese;
        let mut dark_mode = true;
        let mut terminal_auto_connect = true;
        let mut file_size_unit = FileSizeUnit::default();
        let mut screenshot_directory = String::new();
        let mut screenshot_auto_capture = true;
        let mut screenshot_continuous_count = 10_u32;
        let mut screenshot_continuous_interval_seconds = 2_u64;
        let mut diagnostics_open = false;
        let status = UpdateStatus::Idle;
        let mut auto_check = true;
        let mut ai_form = crate::panels::assistant::AiSettingsForm::default();
        let mut quick_commands = crate::quick_commands::QuickCommandStore::default();
        let expected_texts = [
            text(language, "settings.current_version").to_owned(),
            format!("v{}", env!("CARGO_PKG_VERSION")),
            format!("⟳  {}", text(language, "settings.check_updates")),
            text(language, "settings.update.idle").to_owned(),
        ];
        let mut view = SettingsView {
            language: &mut language,
            dark_mode: &mut dark_mode,
            terminal_auto_connect: &mut terminal_auto_connect,
            file_size_unit: &mut file_size_unit,
            screenshot_directory: &mut screenshot_directory,
            screenshot_auto_capture: &mut screenshot_auto_capture,
            screenshot_continuous_count: &mut screenshot_continuous_count,
            screenshot_continuous_interval_seconds: &mut screenshot_continuous_interval_seconds,
            adb_path: Some("adb"),
            diagnostics_open: &mut diagnostics_open,
            update_status: &status,
            auto_check: &mut auto_check,
            ai_form: &mut ai_form,
            quick_commands: &mut quick_commands,
        };

        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 760.0))),
            ..Default::default()
        };
        let accent = egui::Color32::from_rgb(0x2b, 0x6f, 0xf4);
        let mut actions = Vec::new();
        let baseline = context.run(raw.clone(), |ctx| {
            actions = settings::show(ctx, &mut state, &mut view);
        });
        let baseline_accents = accent_rectangles(&baseline, accent);
        // Every piece of the update row (label, version, button, status) must
        // share the row's vertical centre. `ui.horizontal` only allocates a
        // short strip at the top of the row, which used to leave the button
        // and status a few pixels below the two plain labels.
        let centres = painted_text_centres(&baseline, &expected_texts);
        assert_eq!(
            centres.len(),
            expected_texts.len(),
            "the update row should paint all of its labels: {centres:?}"
        );
        let row_centre = centres[0].1;
        for (label, centre) in &centres {
            assert!(
                (centre - row_centre).abs() <= 0.75,
                "{label:?} should sit on the update row's centre line: {centres:?}"
            );
        }

        // The update row sits below the appearance and startup cards; walk
        // the pointer down the control column until the button lights up.
        let mut button_pos = None;
        let mut y = 320.0_f32;
        while y <= 640.0 {
            raw.events = vec![Event::PointerMoved(pos2(445.0, y))];
            let output = context.run(raw.clone(), |ctx| {
                actions = settings::show(ctx, &mut state, &mut view);
            });
            if accent_rectangles(&output, accent) > baseline_accents {
                button_pos = Some(pos2(445.0, y));
                break;
            }
            y += 2.0;
        }
        let button_pos = button_pos.expect("the update check button should react to the pointer");

        raw.events = vec![Event::PointerButton {
            pos: button_pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::default(),
        }];
        let _ = context.run(raw.clone(), |ctx| {
            settings::show(ctx, &mut state, &mut view);
        });
        raw.events = vec![Event::PointerButton {
            pos: button_pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::default(),
        }];
        let _ = context.run(raw.clone(), |ctx| {
            actions = settings::show(ctx, &mut state, &mut view);
        });
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, SettingsAction::CheckForUpdates)),
            "clicking the hovered update button should request an update check"
        );
    }
}
