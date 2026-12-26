//! WebView DevTools session support: socket discovery, local port forwards and
//! the HTTP page list fetched through a forwarded port.

use std::{sync::Arc, time::Duration};

use eframe::egui;
use fadb_adb::AdbTransport;
use fadb_device::DeviceRegistry;
use fadb_domain::{
    BackendEvent, BridgeError, DeviceSerial, DeviceTarget, ErrorCode, OperationId, WebViewPage,
};
use tokio::sync::mpsc;

use super::{send_event, stale_target_error};

const DEVTOOLS_HTTP_TIMEOUT: Duration = Duration::from_secs(4);

/// One local port forward installed for WebView DevTools pages.
///
/// The serial is kept together with the port so a forward is always removed
/// from the device it was created on, even after the selected device changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WebviewForward {
    pub(super) serial: DeviceSerial,
    pub(super) port: u16,
}

pub(super) async fn list_webview_sockets(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    forwards: Arc<std::sync::Mutex<Vec<WebviewForward>>>,
    request_id: OperationId,
    target: DeviceTarget,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    if registry.current_online(&target).is_none() {
        let error = stale_target_error(&target);
        send_event(
            &events,
            &context,
            BackendEvent::WebviewFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    }
    send_event(
        &events,
        &context,
        BackendEvent::WebviewSocketsLoading {
            request_id,
            target: target.clone(),
        },
    )
    .await;
    let stale = forwards
        .lock()
        .map(|mut ports| std::mem::take(&mut *ports))
        .unwrap_or_default();
    for forward in stale {
        let cleanup_transport = Arc::clone(&transport);
        tokio::spawn(async move {
            let _ = cleanup_transport
                .remove_forward(&forward.serial, forward.port)
                .await;
        });
    }
    match transport.list_webview_sockets(&target.serial).await {
        Ok(sockets) => {
            send_event(
                &events,
                &context,
                BackendEvent::WebviewSocketsLoaded {
                    request_id,
                    target,
                    sockets,
                },
            )
            .await;
        }
        Err(error) => {
            send_event(
                &events,
                &context,
                BackendEvent::WebviewFailed {
                    request_id,
                    target,
                    error,
                },
            )
            .await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn list_webview_pages(
    transport: Arc<dyn AdbTransport>,
    registry: &DeviceRegistry,
    forwards: Arc<std::sync::Mutex<Vec<WebviewForward>>>,
    request_id: OperationId,
    target: DeviceTarget,
    socket: String,
    port: u16,
    events: mpsc::Sender<BackendEvent>,
    context: egui::Context,
) {
    if registry.current_online(&target).is_none() {
        let error = stale_target_error(&target);
        send_event(
            &events,
            &context,
            BackendEvent::WebviewFailed {
                request_id,
                target,
                error,
            },
        )
        .await;
        return;
    }
    send_event(
        &events,
        &context,
        BackendEvent::WebviewPagesLoading {
            request_id,
            target: target.clone(),
            socket: socket.clone(),
        },
    )
    .await;
    tokio::spawn(async move {
        if let Err(error) = transport.forward_port(&target.serial, port, &socket).await {
            send_event(
                &events,
                &context,
                BackendEvent::WebviewFailed {
                    request_id,
                    target,
                    error,
                },
            )
            .await;
            return;
        }
        match fetch_devtools_pages(port).await {
            Ok(pages) => {
                if let Ok(mut tracked) = forwards.lock() {
                    let forward = WebviewForward {
                        serial: target.serial.clone(),
                        port,
                    };
                    if !tracked.contains(&forward) {
                        tracked.push(forward);
                    }
                }
                send_event(
                    &events,
                    &context,
                    BackendEvent::WebviewPagesLoaded {
                        request_id,
                        target,
                        socket,
                        port,
                        pages,
                    },
                )
                .await;
            }
            Err(error) => {
                // The forward is useless without a working DevTools endpoint;
                // drop it so the next attempt starts clean.
                let _ = transport.remove_forward(&target.serial, port).await;
                send_event(
                    &events,
                    &context,
                    BackendEvent::WebviewFailed {
                        request_id,
                        target,
                        error,
                    },
                )
                .await;
            }
        }
    });
}

/// Fetches the DevTools HTTP page list through the forwarded local port.
/// The forward stays installed so the returned debugger WebSocket URLs keep
/// working for the UI's "open DevTools" action.
async fn fetch_devtools_pages(port: u16) -> Result<Vec<WebViewPage>, BridgeError> {
    #[derive(serde::Deserialize)]
    struct DevtoolsPage {
        #[serde(default)]
        title: String,
        #[serde(default)]
        url: String,
        #[serde(default, rename = "type")]
        kind: String,
        #[serde(default, rename = "webSocketDebuggerUrl")]
        debugger_url: String,
    }

    let url = format!("http://127.0.0.1:{port}/json/list");
    let client = reqwest::Client::builder()
        .timeout(DEVTOOLS_HTTP_TIMEOUT)
        .build()
        .map_err(|error| {
            BridgeError::new(
                ErrorCode::Internal,
                "webview.pages_unreachable",
                error.to_string(),
            )
        })?;
    let response = client
        .get(&url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| {
            BridgeError::new(
                ErrorCode::AdbFailed,
                "webview.pages_unreachable",
                error.to_string(),
            )
        })?;
    let payload: Vec<DevtoolsPage> =
        response
            .json::<Vec<DevtoolsPage>>()
            .await
            .map_err(|error| {
                BridgeError::new(
                    ErrorCode::Internal,
                    "webview.pages_unreachable",
                    error.to_string(),
                )
            })?;
    Ok(payload
        .into_iter()
        .map(|page| WebViewPage {
            title: page.title,
            url: page.url,
            kind: page.kind,
            debugger_url: page.debugger_url,
        })
        .collect())
}
