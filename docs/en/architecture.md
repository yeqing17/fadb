*[中文](../architecture.md) | English*

# Architecture

Fadb is a Windows desktop application (Rust + egui/eframe) that talks to Android devices through an external `adb` subprocess. The desktop crate also exposes a library target (`pub mod runtime`) so integration tests can inject an alternative transport and drive the real command loop.

```text
egui desktop (apps/fadb-desktop)
  -> bounded typed commands fadb_domain::BackendCommand
backend runtime RuntimeBridge (Tokio thread)
  -> device registry fadb_device::DeviceRegistry
  -> capability crates: fadb-scrcpy / fadb-ai
  -> AdbTransport (fadb-adb::ProcessAdbTransport; fadb-test-support::FakeAdbTransport for tests)
  -> adb server / Android device
  <- bounded typed events fadb_domain::BackendEvent
```

## Crate responsibilities

| Crate | Responsibility |
|---|---|
| `fadb` (`apps/fadb-desktop`) | egui UI (including the settings page), panel state, and the `runtime` module (backend command loop and orchestration of files, mirroring, updates, etc.) |
| `fadb-domain` | Shared models: commands and events, `DeviceTarget` (serial + connection generation), errors, paths |
| `fadb-device` | `DeviceRegistry`: reconciles device snapshots and maintains connection generations and selection |
| `fadb-adb` | `AdbLocator`, the `AdbTransport` abstraction, and `ProcessAdbTransport` (controlled `adb` subprocesses) |
| `fadb-scrcpy` | scrcpy server streaming protocol, OpenH264 decoding, recording |
| `fadb-ai` | AI provider abstraction and the OpenAI-compatible implementation |
| `fadb-test-support` | `FakeAdbTransport`, fault injection, test fixtures |
| `fadb-application` | Reserved application-action and risk-classification definitions; the desktop app does not reference this crate yet and performs application operations through `AdbTransport` and `fadb-domain` directly |

## Rules

1. The egui thread never waits for ADB or filesystem I/O. Commands travel over a bounded channel (capacity 64) to the backend runtime, and events return over another bounded channel.
2. Device operations name an explicit serial. Commands that return device data or perform device actions carry a `DeviceTarget` (serial + connection generation). After a reconnect, results from an older generation are rejected or dropped, and requests bound to a stale target are refused.
3. Streaming sessions (Shell / Logcat) carry session IDs, so expired events are discarded.
4. `AdbTransport` is replaceable by the deterministic `FakeAdbTransport`; integration tests inject it with `RuntimeBridge::spawn_with_transport`.
5. Validation, risk classification, timeouts, cancellation, and cleanup are owned by the backend.
6. UI state, persisted preferences (egui storage), and device-session state are separate types.
7. Capabilities the device does not support are represented explicitly rather than as invented zero values.

## Runtime

- **Startup**: `RuntimeBridge::spawn` creates a Tokio runtime (2 worker threads) on a thread named `fadb-backend` and runs the `run_backend` command loop. The UI posts commands with `try_send` and collects events with `drain`.
- **Device tracking**: the device list is polled every 3 seconds; `DeviceRegistry::reconcile` reconciles snapshots and maintains connection generations. Results such as device overviews are bound to a `DeviceTarget`, and are checked against the currently selected connection before they touch UI state.
- **Background tasks**: device query commands (overview, processes, performance, application list and details, directory listing, screenshots, layout, APK install, mirror page listing, pairing, wireless debugging, etc.) run in spawned tasks so a single slow device request no longer blocks the command loop or shell input. Device-list polling and manual refresh, Shell/Logcat session establishment, and `adb connect` / `adb disconnect` followed by a device refresh also run on background tasks; results come back to the control loop, which updates the device registry or registers sessions.
- **Transport adapter**: controlled `adb` subprocesses handle device listing (`adb devices -l`), interactive shells (`adb shell -tt`), screenshots (`adb exec-out screencap -p`), and file transfers (`adb push/pull`), among others.
- **Long-running tasks**: Shell / Logcat are held by a `ShellSessionHandle`, which can be cancelled and ends its subprocess on drop. File transfers, mirror sessions, and update downloads use `CancellationToken`s and define their own timeouts (300 seconds for file transfers and APK installation, 15 seconds for mirror startup, etc.).
- **In-app updates**: the newest GitHub and Gitee releases are queried together and chosen by version and source; the download is staged and verified with SHA256, then the user confirms a restart to replace the executable.
- **Exit cleanup**: `RuntimeBridge::shutdown` cancels the backend tasks and waits briefly for them to finish; the window exit hook calls it, closing open Shell and Logcat sessions, cancelling file transfers and update downloads, letting the mirror task release its resources, and removing WebView debug port forwards.
- **Module layout**: `apps/fadb-desktop/src/runtime.rs` keeps the command loop and sessions/applications orchestration; updates, mirroring, WebView, AI, file/screenshot operations, device discovery/connections/overview loading, and application listing/details/package actions/key events are split into `runtime/update.rs`, `runtime/mirror.rs`, `runtime/webview.rs`, `runtime/ai.rs`, `runtime/files.rs`, `runtime/device.rs`, and `runtime/applications.rs`, and failure diagnostics `runtime/diagnostics.rs`, and Shell/Logcat session handshakes, registration, input routing and output coalescing `runtime/shell.rs`; backend thread ownership and shutdown resource release `runtime/lifecycle.rs`. The desktop `apps/fadb-desktop/src/app.rs` keeps window state, the top bar/side bar, the diagnostics window, and frame orchestration; update state/actions, the AI assistant UI, the device-manager window, backend event dispatch, and window chrome (top bar, brand block, sidebar navigation, window-control buttons) are split into `app/update.rs`, `app/ai.rs`, `app/device_manager.rs`, `app/events.rs`, `app/chrome.rs`, and persisted preferences (storage keys, endpoint history, quick commands, language mapping, AI settings snapshots) are split into `app/storage.rs`.
- **Native protocols**: native ADB host protocol, shell-v2, sync, and similar work are not on the current roadmap (see `docs/feature-matrix.md`); device communication goes through external `adb` subprocess transports.

## Project structure

- `apps/fadb-desktop/src/lib.rs` re-exports only the `runtime` module for integration tests; `apps/fadb-desktop/src/main.rs` uses `mod runtime;` to build the desktop binary from the same source file.
- Cross-crate integration tests for the core flows live in `apps/fadb-desktop/tests/fake_backend_flows.rs` and drive the real command loop and event stream through the injected `FakeAdbTransport`.
- The fake transport supports one-shot fault injection (failure or hold) per operation — including device listings, endpoint connect/disconnect, overviews, process/application/directory listings, and Shell/Logcat starts — so tests cover slow requests not stalling the command loop and failures being reported with their original event semantics.
