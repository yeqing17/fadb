//! AI provider lifecycle and chat requests for the backend control loop.
//!
//! The provider slot lives in `run_backend`; this module owns the operations
//! that install it, clear it, and send chat requests through it. API keys stay
//! inside the provider's in-memory config and are never logged.

use std::sync::Arc;

use eframe::egui;

use fadb_domain::{BackendEvent, BridgeError, ErrorCode, OperationId};
use tokio::sync::mpsc;
use tracing::{info, warn};

use super::{fake_backend_enabled, send_event};

/// Resolve the AI provider for this session.
///
/// A placeholder fake provider is advertised in fake mode; otherwise the
/// session starts unconfigured and the UI installs a real provider with
/// `ConfigureAi`, which reports `AiReady`/`AiUnavailable`.
pub(super) async fn initialize_ai(
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) -> Option<Arc<dyn fadb_ai::AiProvider>> {
    if fake_backend_enabled() {
        let provider: Arc<dyn fadb_ai::AiProvider> = Arc::new(fadb_ai::FakeAiProvider::new());
        send_event(
            events,
            context,
            BackendEvent::AiReady {
                kind: provider.kind().to_owned(),
                model: provider.model().to_owned(),
            },
        )
        .await;
        return Some(provider);
    }

    send_event(
        events,
        context,
        BackendEvent::AiUnavailable {
            reason: "no provider configured".to_owned(),
        },
    )
    .await;
    None
}

/// Install or remove the session's AI provider in response to `ConfigureAi`.
///
/// The API key travels only through the command and the provider's in-memory
/// config; it is never logged and never included in error details.
pub(super) async fn configure_ai(
    provider_slot: &mut Option<Arc<dyn fadb_ai::AiProvider>>,
    settings: Option<fadb_domain::AiSettings>,
    events: &mpsc::Sender<BackendEvent>,
    context: &egui::Context,
) {
    let Some(settings) = settings else {
        *provider_slot = None;
        send_event(
            events,
            context,
            BackendEvent::AiUnavailable {
                reason: "disabled by user".to_owned(),
            },
        )
        .await;
        return;
    };
    let config = fadb_ai::AiProviderConfig {
        kind: fadb_ai::OPENAI_COMPATIBLE_KIND.to_owned(),
        endpoint: settings.endpoint,
        model: settings.model,
        auth: fadb_ai::AuthTokenSource::Inline {
            value: settings.api_key,
        },
        timeout_seconds: settings.timeout_seconds,
    };
    match fadb_ai::OpenAiCompatibleProvider::new(config) {
        Ok(provider) => {
            let kind = fadb_ai::AiProvider::kind(&provider).to_owned();
            let model = fadb_ai::AiProvider::model(&provider).to_owned();
            info!(kind = %kind, model = %model, "AI provider configured");
            *provider_slot = Some(Arc::new(provider));
            send_event(events, context, BackendEvent::AiReady { kind, model }).await;
        }
        Err(error) => {
            *provider_slot = None;
            warn!(reason = %error, "AI configuration rejected");
            send_event(
                events,
                context,
                BackendEvent::AiUnavailable {
                    reason: error.to_string(),
                },
            )
            .await;
        }
    }
}

pub(super) async fn run_ai_chat(
    provider: Option<Arc<dyn fadb_ai::AiProvider>>,
    request_id: OperationId,
    prompt: String,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    let Some(provider) = provider else {
        send_event(
            &events,
            &context,
            BackendEvent::AiChatFailed {
                request_id,
                error: BridgeError::new(
                    ErrorCode::Internal,
                    "ai.not_configured",
                    "no AI provider is configured",
                ),
            },
        )
        .await;
        return;
    };

    let request = fadb_ai::ChatRequest::new(vec![
        fadb_ai::ChatMessage::new(fadb_ai::ChatRole::System, FADB_SYSTEM_PROMPT),
        fadb_ai::ChatMessage::user(prompt),
    ])
    .authorized_by(
        fadb_ai::ContextAuthorization::none().grant(fadb_ai::ContextGrant::SystemPrompt),
    );

    let result = provider.complete(&request).await;
    match result {
        Ok(response) => {
            send_event(
                &events,
                &context,
                BackendEvent::AiChatCompleted {
                    request_id,
                    reply: response.message.content,
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                &events,
                &context,
                BackendEvent::AiChatFailed {
                    request_id,
                    error: BridgeError::new(
                        ErrorCode::Internal,
                        "ai.request_failed",
                        error.to_string(),
                    ),
                },
            )
            .await;
        }
    }
}

const FADB_SYSTEM_PROMPT: &str = "You are Fadb's assistant. Fadb is a pure-Rust Android debugging \
desktop app and has no command-line tool of its own. Every command you suggest must be a standard \
ADB command starting with `adb` (for example `adb shell cat /proc/meminfo`); never invent a \
`fadb` CLI. Answer in the user's language. Keep replies concise and focused on Android debugging, \
ADB, and the device the user is testing.";
