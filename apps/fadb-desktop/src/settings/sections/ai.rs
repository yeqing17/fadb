//! AI assistant settings: a provider preset plus the OpenAI-compatible
//! endpoint, model, API key and timeout used by the assistant runtime.

use eframe::egui;

use super::super::{AiFeedback, SettingsAction, SettingsPanelState, SettingsView, components};
use crate::i18n::{Language, text};

/// Quick-pick presets for common OpenAI-compatible providers. Selecting one
/// fills the endpoint; every field stays editable, so gateways and self-hosted
/// deployments remain possible through "Custom".
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AiProviderPreset {
    OpenAi,
    DeepSeek,
    Zhipu,
    Ollama,
    Custom,
}

impl AiProviderPreset {
    pub(crate) const ALL: [Self; 5] = [
        Self::OpenAi,
        Self::DeepSeek,
        Self::Zhipu,
        Self::Ollama,
        Self::Custom,
    ];

    const fn key(self) -> &'static str {
        match self {
            Self::OpenAi => "settings.ai.provider.openai",
            Self::DeepSeek => "settings.ai.provider.deepseek",
            Self::Zhipu => "settings.ai.provider.zhipu",
            Self::Ollama => "settings.ai.provider.ollama",
            Self::Custom => "settings.ai.provider.custom",
        }
    }

    /// Base URL (without `/chat/completions`) this preset fills in. `None`
    /// leaves the current endpoint untouched for a custom gateway.
    const fn endpoint(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::DeepSeek => Some("https://api.deepseek.com/v1"),
            Self::Zhipu => Some("https://open.bigmodel.cn/api/paas/v4"),
            Self::Ollama => Some("http://localhost:11434/v1"),
            Self::Custom => None,
        }
    }

    const fn model_hint(self) -> &'static str {
        match self {
            Self::OpenAi | Self::Custom => "gpt-4o-mini",
            Self::DeepSeek => "deepseek-chat",
            Self::Zhipu => "glm-4.6",
            Self::Ollama => "qwen2.5:7b",
        }
    }

    /// Detects the preset from the endpoint currently in the form, ignoring
    /// case, surrounding whitespace, trailing slashes and a full
    /// `/chat/completions` suffix (which the runtime also accepts).
    pub(crate) fn from_endpoint(endpoint: &str) -> Self {
        let endpoint = normalized_endpoint(endpoint);
        Self::ALL
            .iter()
            .copied()
            .find(|preset| {
                preset
                    .endpoint()
                    .is_some_and(|candidate| normalized_endpoint(candidate) == endpoint)
            })
            .unwrap_or(Self::Custom)
    }
}

fn normalized_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let base = trimmed.strip_suffix("/chat/completions").unwrap_or(trimmed);
    base.trim_end_matches('/').to_ascii_lowercase()
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
    view: &mut SettingsView<'_>,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();

    components::card(
        ui,
        "✨",
        text(language, "settings.section.ai_provider"),
        |ui| {
            let mut edited = false;
            provider_form(ui, language, view, &mut edited);
            if edited {
                state.ai_feedback = None;
            }
            action_buttons(ui, language, state, view, &mut actions);
        },
    );

    ui.add_space(16.0);
    privacy_card(ui, language);
    ui.add_space(8.0);
    actions
}

fn provider_form(
    ui: &mut egui::Ui,
    language: Language,
    view: &mut SettingsView<'_>,
    edited: &mut bool,
) {
    let selected = AiProviderPreset::from_endpoint(&view.ai_form.endpoint);
    let labels = [
        text(language, "settings.ai.provider"),
        text(language, "ai_endpoint"),
        text(language, "ai_model_name"),
        text(language, "ai_api_key"),
        text(language, "ai_timeout_seconds"),
    ];
    let label_width = components::label_column_width(ui, &labels);
    components::setting_row_aligned(ui, labels[0], None, label_width, |ui| {
        components::with_outline_button_style(ui, |ui| {
            egui::ComboBox::from_id_salt("settings-ai-provider")
                .selected_text(text(language, selected.key()))
                .width(220.0)
                .show_ui(ui, |ui| {
                    for preset in AiProviderPreset::ALL {
                        if ui
                            .selectable_label(preset == selected, text(language, preset.key()))
                            .clicked()
                            && let Some(endpoint) = preset.endpoint()
                        {
                            endpoint.clone_into(&mut view.ai_form.endpoint);
                            *edited = true;
                        }
                    }
                });
        });
    });

    let endpoint_hint = selected.endpoint().unwrap_or("https://api.openai.com/v1");
    components::setting_row_aligned(ui, labels[1], None, label_width, |ui| {
        *edited |= ui
            .add(
                egui::TextEdit::singleline(&mut view.ai_form.endpoint)
                    .desired_width(380.0)
                    .hint_text(endpoint_hint),
            )
            .changed();
    });
    components::setting_row_aligned(ui, labels[2], None, label_width, |ui| {
        *edited |= ui
            .add(
                egui::TextEdit::singleline(&mut view.ai_form.model)
                    .desired_width(300.0)
                    .hint_text(selected.model_hint()),
            )
            .changed();
    });
    components::setting_row_aligned(ui, labels[3], None, label_width, |ui| {
        *edited |= ui
            .add(
                egui::TextEdit::singleline(&mut view.ai_form.api_key)
                    .desired_width(380.0)
                    .hint_text("sk-...")
                    .password(true),
            )
            .changed();
    });
    components::setting_row_aligned(ui, labels[4], None, label_width, |ui| {
        *edited |= ui
            .add(
                egui::TextEdit::singleline(&mut view.ai_form.timeout)
                    .desired_width(80.0)
                    .hint_text("30"),
            )
            .changed();
    });
}

fn action_buttons(
    ui: &mut egui::Ui,
    language: Language,
    state: &mut SettingsPanelState,
    view: &SettingsView<'_>,
    actions: &mut Vec<SettingsAction>,
) {
    ui.horizontal_centered(|ui| {
        if components::primary_button(ui, text(language, "ai_save")).clicked() {
            if let Some(settings) = view.ai_form.to_settings() {
                actions.push(SettingsAction::ConfigureAi(Some(settings)));
                state.ai_feedback = Some(AiFeedback::Saved);
            } else {
                state.ai_feedback = Some(AiFeedback::Invalid);
            }
        }
        if components::outline_button(ui, text(language, "ai_disable")).clicked() {
            actions.push(SettingsAction::ConfigureAi(None));
            state.ai_feedback = Some(AiFeedback::Disabled);
        }
        if let Some(feedback) = state.ai_feedback {
            let color = match feedback {
                AiFeedback::Invalid => ui.visuals().error_fg_color,
                AiFeedback::Saved | AiFeedback::Disabled => ui.visuals().text_color(),
            };
            ui.label(
                egui::RichText::new(text(language, feedback.key()))
                    .size(12.5)
                    .color(color),
            );
        }
    });
}

fn privacy_card(ui: &mut egui::Ui, language: Language) {
    components::card(
        ui,
        "ℹ",
        text(language, "settings.section.ai_privacy"),
        |ui| {
            ui.label(egui::RichText::new(text(language, "ai_settings_hint")).size(13.0));
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(text(language, "assistant_privacy_note"))
                    .size(12.5)
                    .weak(),
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_presets_match_their_endpoints_in_any_reasonable_spelling() {
        assert_eq!(
            AiProviderPreset::from_endpoint("https://api.openai.com/v1"),
            AiProviderPreset::OpenAi
        );
        assert_eq!(
            AiProviderPreset::from_endpoint("  HTTPS://API.OPENAI.COM/V1/  "),
            AiProviderPreset::OpenAi
        );
        assert_eq!(
            AiProviderPreset::from_endpoint("https://api.openai.com/v1/chat/completions"),
            AiProviderPreset::OpenAi
        );
        assert_eq!(
            AiProviderPreset::from_endpoint("https://api.deepseek.com/v1/"),
            AiProviderPreset::DeepSeek
        );
        assert_eq!(
            AiProviderPreset::from_endpoint("https://open.bigmodel.cn/api/paas/v4"),
            AiProviderPreset::Zhipu
        );
        assert_eq!(
            AiProviderPreset::from_endpoint("http://localhost:11434/v1"),
            AiProviderPreset::Ollama
        );
        assert_eq!(
            AiProviderPreset::from_endpoint("http://127.0.0.1:8000/v1"),
            AiProviderPreset::Custom
        );
        assert_eq!(
            AiProviderPreset::from_endpoint(""),
            AiProviderPreset::Custom
        );
    }

    #[test]
    fn every_non_custom_preset_round_trips_through_its_endpoint() {
        for preset in [
            AiProviderPreset::OpenAi,
            AiProviderPreset::DeepSeek,
            AiProviderPreset::Zhipu,
            AiProviderPreset::Ollama,
        ] {
            let endpoint = preset.endpoint().expect("preset has an endpoint");
            assert_eq!(AiProviderPreset::from_endpoint(endpoint), preset);
        }
        assert_eq!(AiProviderPreset::Custom.endpoint(), None);
    }
}
