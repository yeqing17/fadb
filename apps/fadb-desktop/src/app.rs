use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Stroke};
use fadb_domain::{
    AdbEndpoint, AiSettings, BackendCommand, BackendEvent, BridgeError, DeviceOverview,
    DeviceRecord, DeviceSerial, DeviceSnapshot, DeviceState, DeviceTarget, UpdateCheckOutcome,
    UpdateInfo,
};

use crate::{
    DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE,
    i18n::{Language, adb_download_url, error_hint, error_title, text},
    panels::{
        applications, assistant, files, layout, logcat, mirror, overview, performance, processes,
        screenshot, shell, webview,
    },
    platform,
    quick_commands::{QuickCommand, QuickCommandStore},
    runtime::{MirrorFrameBuffer, RuntimeBridge, staged_update_path},
    theme, wireless,
};

const RECENT_ENDPOINTS_STORAGE_KEY: &str = "fadb.recent_adb_endpoints";
const AI_SETTINGS_STORAGE_KEY: &str = "fadb.ai_settings";
const QUICK_COMMANDS_STORAGE_KEY: &str = "fadb.shell_quick_commands";
/// Storage key for the screenshot output directory (empty = default).
const SCREENSHOT_DIRECTORY_STORAGE_KEY: &str = "fadb.screenshot_directory";
const MAX_RECENT_ENDPOINTS: usize = 8;
const SLOGAN: &str = "a featherweight ADB toolbox, in Rust";
/// How long the pointer must rest on the logo before the slogan shows.
const SLOGAN_HOVER_SECONDS: f32 = 1.5;
/// Downward offset of the brand group so its bottom edge lines up with the
/// device selector's box on the same bar.
const BRAND_DROP_PT: f32 = 2.0;
/// Width of the left navigation panel. The top bar aligns the device
/// selector's left edge to this boundary, so the two must share the
/// constant.
const NAVIGATION_WIDTH: f32 = 125.0;
/// Width of the navigation panel when collapsed to the icon-only rail.
const COLLAPSED_NAVIGATION_WIDTH: f32 = 40.0;
/// Storage key remembering whether the navigation rail is collapsed.
const NAVIGATION_COLLAPSED_STORAGE_KEY: &str = "fadb.navigation_collapsed";
/// Storage key for the terminal's connect-on-open toggle (default on).
const TERMINAL_AUTO_CONNECT_STORAGE_KEY: &str = "fadb.terminal_auto_connect";
/// Storage key for the files panel's size column unit (default MB).
const FILE_SIZE_UNIT_STORAGE_KEY: &str = "fadb.file_size_unit";
/// Storage key for update-check preferences (auto flag + last success).
const UPDATE_CHECK_STORAGE_KEY: &str = "fadb.update_check";
/// Minimum interval between *automatic* update checks; the settings button
/// always fires. Keeps clear of GitHub's unauthenticated rate limit.
const UPDATE_AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Delay after launch before the automatic update check fires, so startup
/// work (adb detection, device refresh) goes first.
const UPDATE_STARTUP_DELAY: Duration = Duration::from_secs(5);
/// Horizontal inner margin of the top-bar frame.
const TOP_BAR_MARGIN_X: i8 = 12;
/// Performance panel poll gate in milliseconds. The backend answers as fast
/// as the device allows (each sample shells out several times), so this is
/// an upper bound on the rate, not a promise.
const PERFORMANCE_POLL_MILLIS: u64 = 500;
/// How long a connect's auto-select stays armed. Normally the device list
/// shows the endpoint within a second of `AdbConnected`; the bound only
/// keeps a stale marker from stealing a much later selection.
const PENDING_SELECT_TTL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Panel {
    Overview,
    Files,
    Applications,
    Processes,
    Performance,
    Shell,
    Layout,
    Screenshot,
    Logcat,
    WebView,
    Mirror,
}

impl Panel {
    const ALL: [Self; 11] = [
        Self::Overview,
        Self::Files,
        Self::Applications,
        Self::Processes,
        Self::Performance,
        Self::Shell,
        Self::Layout,
        Self::Screenshot,
        Self::Logcat,
        Self::WebView,
        Self::Mirror,
    ];

    const fn key(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Files => "files",
            Self::Applications => "applications",
            Self::Processes => "processes",
            Self::Performance => "performance",
            Self::Shell => "shell",
            Self::Layout => "layout",
            Self::Screenshot => "screenshot",
            Self::Logcat => "logcat",
            Self::WebView => "webview",
            Self::Mirror => "mirror",
        }
    }

    /// Emoji shown for the panel on the collapsed navigation rail.
    const fn icon(self) -> &'static str {
        match self {
            Self::Overview => "📊",
            Self::Files => "📁",
            Self::Applications => "📦",
            Self::Processes => "📋",
            Self::Performance => "⚡",
            Self::Shell => "💻",
            Self::Layout => "🔍",
            Self::Screenshot => "📷",
            Self::Logcat => "📜",
            Self::WebView => "🌐",
            Self::Mirror => "📺",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
// Dev hooks add more flags to the (already small) set of plain bools.
#[allow(clippy::struct_excessive_bools)]
struct WindowState {
    devices: bool,
    diagnostics: bool,
    ai_settings: bool,
    settings: bool,
}

/// Lifecycle of the update check and download shown in the settings window
/// (and toasted when a check that ran unnoticed at startup finds something).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum UpdateStatus {
    /// No check has run yet this launch.
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    /// A verified binary is streaming to disk. `total` stays `None` when the
    /// server did not advertise a content length (the bar then animates).
    Downloading {
        info: UpdateInfo,
        received: u64,
        total: Option<u64>,
    },
    /// Verified and staged next to the running exe, waiting for the
    /// user-picked restart moment.
    Downloaded,
    Failed {
        message_key: &'static str,
        detail: String,
        hint_key: &'static str,
    },
}

/// Update-check UI state plus the persisted preferences.
#[derive(Debug)]
struct UpdateState {
    status: UpdateStatus,
    /// Whether the automatic startup check is enabled (persisted).
    auto_check: bool,
    /// Unix seconds of the last *successful* check (persisted); failures
    /// never update it so a temporarily offline machine retries next launch.
    last_check_epoch: Option<i64>,
    /// The startup gate fires at most once per launch.
    startup_check_sent: bool,
}

impl UpdateState {
    fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let prefs = storage
            .and_then(|storage| storage.get_string(UPDATE_CHECK_STORAGE_KEY))
            .and_then(|stored| serde_json::from_str::<UpdatePrefs>(&stored).ok());
        Self {
            status: UpdateStatus::Idle,
            auto_check: prefs.as_ref().is_none_or(|prefs| prefs.auto_check),
            last_check_epoch: prefs.as_ref().and_then(|prefs| prefs.last_check_epoch),
            startup_check_sent: false,
        }
    }
}

/// The part of [`UpdateState`] that round-trips through local storage.
#[derive(serde::Deserialize, serde::Serialize)]
struct UpdatePrefs {
    auto_check: bool,
    last_check_epoch: Option<i64>,
}

/// One remembered network endpoint.
///
/// Only [`Self::pinned`] entries are written to storage: a device used for
/// long-term debugging can be kept, while DHCP addresses that change every
/// day stay session-only and are gone after the app exits. The flattened
/// shape also reads the old format (a bare endpoint object), which
/// deserializes as unpinned and is therefore dropped on the next save.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
struct RememberedEndpoint {
    #[serde(flatten)]
    endpoint: AdbEndpoint,
    #[serde(default)]
    pinned: bool,
}

// Dev hooks add one more flag to the (already small) set of plain bools.
#[allow(clippy::struct_excessive_bools)]
pub struct FadbApp {
    runtime: RuntimeBridge,
    snapshot: DeviceSnapshot,
    /// Last overview per connection generation. Cached so switching back to
    /// a device paints its card immediately while a fresh read runs;
    /// entries are pruned as soon as their target disappears, so this never
    /// becomes a history of disconnected devices.
    overviews: HashMap<DeviceTarget, DeviceOverview>,
    loading_overview: bool,
    shell: shell::ShellPanelState,
    screenshot: screenshot::ScreenshotPanelState,
    assistant: assistant::AssistantPanelState,
    /// Whether the assistant dock panel is shown on the right of the main
    /// window. In-window on purpose: no second OS window, so no flashing,
    /// Alt+Tab duplication, or window-ownership hacks.
    assistant_open: bool,
    /// Whether a window-resize BeginResize command was already sent for the
    /// current pointer press (see `handle_window_resize`).
    resize_sent: bool,
    /// When the pointer started hovering the top-bar logo, for the slogan
    /// easter egg (`None` while not hovering).
    logo_hover_started: Option<std::time::Instant>,
    /// Whether the left navigation rail is collapsed to icons only.
    navigation_collapsed: bool,
    /// Whether switching to the terminal panel connects the selected device
    /// automatically (persisted, default on).
    terminal_auto_connect: bool,
    /// Unit the files panel's size column renders in (persisted, default MB).
    file_size_unit: files::FileSizeUnit,
    /// User-configured screenshot output directory (persisted). Empty means
    /// `<current directory>/screenshots`; relative paths resolve against the
    /// current directory at save time.
    screenshot_directory: String,
    ai_form: assistant::AiSettingsForm,
    files: files::FilesPanelState,
    applications: applications::ApplicationsPanelState,
    processes: processes::ProcessesPanelState,
    performance: performance::PerformancePanelState,
    logcat: logcat::LogcatPanelState,
    layout: layout::LayoutPanelState,
    webview: webview::WebviewPanelState,
    /// Live video mirroring for the selected device.
    mirror: mirror::MirrorPanelState,
    /// Shared decoded-frame buffer written by the backend session task.
    mirror_frames: Arc<Mutex<MirrorFrameBuffer>>,
    /// Wireless-debugging section of the device-manager window.
    wireless: wireless::WirelessState,
    last_process_refresh: Option<Instant>,
    last_performance_refresh: Option<Instant>,
    last_application_load: Option<Instant>,
    active_panel: Panel,
    language: Language,
    dark_mode: bool,
    adb_path: Option<String>,
    adb_version: Option<String>,
    recent_endpoints: Vec<RememberedEndpoint>,
    endpoint_host: String,
    endpoint_port: String,
    connecting_endpoint: Option<AdbEndpoint>,
    /// Set when the user asks for a connect: the endpoint's adb target is
    /// auto-selected as soon as a device list shows it online, so a fresh
    /// connect needs no separate 选择 click. Expires after
    /// [`PENDING_SELECT_TTL`].
    pending_select: Option<(String, Instant)>,
    last_error: Option<BridgeError>,
    /// Update-check state surfaced in the settings window's about section.
    update_state: UpdateState,
    /// When the app started, gating the automatic update check.
    launched_at: Instant,
    /// Transient confirmation shown at the bottom of the content area
    /// (e.g. after a click-to-copy in the overview).
    toast: Option<Toast>,
    windows: WindowState,
    /// Dev-only (`FADB_SELECT=1`): pick the first discovered device so
    /// visual checks run without touching the device combo box.
    auto_select_requested: bool,
    /// The app flag additionally selects the first listed application once
    /// loaded, so screenshots include the details pane.
    auto_select_app: bool,
}

impl FadbApp {
    #[allow(clippy::too_many_lines)]
    pub fn new(creation_context: &eframe::CreationContext<'_>) -> Self {
        theme::configure(&creation_context.egui_ctx);
        platform::apply_window_chrome(creation_context);
        let runtime = RuntimeBridge::spawn(creation_context.egui_ctx.clone());
        let mirror_frames = runtime.mirror_frames();
        let stored_ai = load_ai_settings(creation_context.storage);
        let mut app = Self {
            runtime,
            snapshot: DeviceSnapshot::default(),
            overviews: HashMap::new(),
            loading_overview: false,
            shell: shell::ShellPanelState::default(),
            screenshot: screenshot::ScreenshotPanelState::default(),
            assistant: assistant::AssistantPanelState::default(),
            assistant_open: false,
            resize_sent: false,
            logo_hover_started: None,
            navigation_collapsed: creation_context
                .storage
                .and_then(|storage| storage.get_string(NAVIGATION_COLLAPSED_STORAGE_KEY))
                .is_some_and(|stored| stored == "1"),
            // Absent key means the default: auto-connect on.
            terminal_auto_connect: creation_context
                .storage
                .and_then(|storage| storage.get_string(TERMINAL_AUTO_CONNECT_STORAGE_KEY))
                .is_none_or(|stored| stored == "1"),
            file_size_unit: creation_context
                .storage
                .and_then(|storage| storage.get_string(FILE_SIZE_UNIT_STORAGE_KEY))
                .and_then(|stored| files::FileSizeUnit::from_symbol(&stored))
                .unwrap_or_default(),
            screenshot_directory: creation_context
                .storage
                .and_then(|storage| storage.get_string(SCREENSHOT_DIRECTORY_STORAGE_KEY))
                .unwrap_or_default(),
            ai_form: assistant::AiSettingsForm::from_settings(stored_ai.as_ref()),
            files: files::FilesPanelState::default(),
            applications: applications::ApplicationsPanelState::default(),
            processes: processes::ProcessesPanelState::default(),
            performance: performance::PerformancePanelState::default(),
            logcat: logcat::LogcatPanelState::default(),
            layout: layout::LayoutPanelState::default(),
            webview: webview::WebviewPanelState::default(),
            mirror: mirror::MirrorPanelState::new(),
            mirror_frames,
            wireless: wireless::WirelessState::default(),
            last_process_refresh: None,
            last_performance_refresh: None,
            last_application_load: None,
            active_panel: Panel::Overview,
            language: Language::Chinese,
            dark_mode: true,
            adb_path: None,
            adb_version: None,
            recent_endpoints: load_recent_endpoints(creation_context.storage),
            endpoint_host: String::new(),
            endpoint_port: "5555".to_owned(),
            connecting_endpoint: None,
            pending_select: None,
            last_error: None,
            update_state: UpdateState::load(creation_context.storage),
            launched_at: Instant::now(),
            toast: None,
            windows: WindowState::default(),
            auto_select_requested: std::env::var_os("FADB_SELECT").is_some(),
            auto_select_app: std::env::var_os("FADB_SELECT").is_some(),
        };
        // Reconnect automatically when complete settings were persisted; the
        // key is required so a half-configured install still shows the setup
        // prompt instead of failing every request with 401.
        app.shell.quick_commands = load_quick_commands(creation_context.storage);
        if let Some(settings) =
            stored_ai.filter(|settings| settings.is_usable() && !settings.api_key.trim().is_empty())
        {
            let _ = app
                .runtime
                .try_send(BackendCommand::ConfigureAi(Some(settings)));
        }
        // Dev convenience for visual checks: start with the assistant dock
        // open (pair with FADB_FAKE=1 for offline runs). Setting the
        // value to "2" additionally seeds a demo transcript so the chat
        // bubbles can be inspected without typing.
        if std::env::var_os("FADB_ASSISTANT").is_some() {
            app.assistant_open = true;
            if std::env::var("FADB_ASSISTANT").as_deref() == Ok("2") {
                app.assistant.seed_demo_transcript();
            }
        }
        // Dev hook for screenshots: open the device-manager window at start.
        if std::env::var_os("FADB_DEVICES").is_some() {
            app.windows.devices = true;
        }
        // Same idea for panel screenshots: `FADB_PANEL=applications`
        // starts on that panel (values are the panel i18n keys).
        if let Some(panel) = std::env::var_os("FADB_PANEL")
            .and_then(|value| value.into_string().ok())
            .and_then(|value| {
                Panel::ALL
                    .iter()
                    .copied()
                    .find(|panel| panel.key() == value)
            })
        {
            app.active_panel = panel;
        }
        // Shell-panel screenshots: `FADB_QUICK_COMMANDS=10` seeds that
        // many synthetic quick commands, so the two-row toolbar cap and the ⋯
        // overflow menu can be inspected without typing them in by hand.
        if let Some(count) = std::env::var_os("FADB_QUICK_COMMANDS")
            .and_then(|value| value.into_string().ok())
            .and_then(|value| value.trim().parse::<usize>().ok())
        {
            for index in 0..count {
                app.shell.quick_commands.commands.push(QuickCommand::new(
                    format!("示例命令 {}", index + 1),
                    format!("echo demo-{}", index + 1),
                    true,
                ));
            }
        }
        app
    }

    // A flat event switch: verbose but exhaustive over BackendEvent, so a
    // new event forces a decision here.
    #[allow(clippy::too_many_lines)]
    fn process_events(&mut self) {
        for event in self.runtime.drain() {
            self.shell.handle_event(&event);
            self.screenshot
                .handle_event(&self.runtime.context(), &event);
            self.assistant.handle_event(&event);
            let application_commands = self.applications.handle_event(&event);
            for command in application_commands {
                self.send(command);
            }
            self.processes.handle_event(&event);
            self.performance.handle_event(&event);
            let file_commands = self.files.handle_event(self.language, &event);
            for command in file_commands {
                self.send(command);
            }
            self.logcat.handle_event(&event);
            self.layout.handle_event(&event);
            self.webview.handle_event(&event);
            self.wireless.handle_event(&event);
            self.mirror.handle_event(&event);
            match event {
                BackendEvent::AdbReady { path, version } => {
                    self.adb_path = Some(path);
                    self.adb_version = Some(version);
                    self.last_error = None;
                }
                BackendEvent::AdbUnavailable(error) => self.last_error = Some(error),
                BackendEvent::AdbConnecting(endpoint) => {
                    self.connecting_endpoint = Some(endpoint);
                    self.last_error = None;
                }
                BackendEvent::AdbConnected(endpoint) => {
                    self.connecting_endpoint = None;
                    self.remember_endpoint(endpoint);
                    self.last_error = None;
                }
                BackendEvent::AdbConnectFailed { endpoint, error } => {
                    self.connecting_endpoint = None;
                    self.pending_select = None;
                    self.last_error = Some(BridgeError::new(
                        error.code,
                        error.message_key,
                        format!("{} ({endpoint})", error.detail),
                    ));
                }
                BackendEvent::UpdateChecked(result) => match result {
                    Ok(outcome) => {
                        // Only a successful round-trip refreshes the throttle
                        // timestamp; failures retry on the next launch.
                        self.update_state.last_check_epoch = Some(now_epoch_secs());
                        self.update_state.status = match outcome {
                            UpdateCheckOutcome::UpToDate => UpdateStatus::UpToDate,
                            UpdateCheckOutcome::Available(info) => {
                                // The settings window may be closed (the
                                // startup check), so toast as well.
                                self.toast = Some(Toast {
                                    text: format!(
                                        "{} v{}",
                                        text(self.language, "update.available"),
                                        info.version
                                    ),
                                    born: Instant::now(),
                                    lifetime: UPDATE_TOAST_LIFETIME,
                                });
                                UpdateStatus::Available(info)
                            }
                        };
                    }
                    Err(error) => {
                        self.update_state.status = UpdateStatus::Failed {
                            message_key: "update.check_failed",
                            detail: error.detail,
                            hint_key: "update.check_failed_hint",
                        };
                    }
                },
                BackendEvent::UpdateDownloadProgress { received, total } => {
                    // Progress for an attempt the UI already gave up on
                    // (cancelled) lands here and is dropped by the guard.
                    if let UpdateStatus::Downloading {
                        received: seen,
                        total: seen_total,
                        ..
                    } = &mut self.update_state.status
                    {
                        *seen = received;
                        if total.is_some() {
                            *seen_total = total;
                        }
                    }
                }
                BackendEvent::UpdateDownloadFinished(Err(error))
                    if error.message_key == "update.cancelled" => {}
                BackendEvent::UpdateDownloadFinished(result) => {
                    // A cancel puts the status back to Available before the
                    // backend's acknowledgement arrives, so only still-downloading
                    // states accept the outcome.
                    if matches!(self.update_state.status, UpdateStatus::Downloading { .. }) {
                        match result {
                            Ok(()) => self.update_state.status = UpdateStatus::Downloaded,
                            Err(error) => {
                                self.update_state.status = UpdateStatus::Failed {
                                    message_key: "update.download_failed",
                                    detail: error.detail,
                                    hint_key: "update.download_failed_hint",
                                };
                            }
                        }
                    }
                }
                BackendEvent::DevicesChanged(snapshot) => {
                    // Drop cached overviews for connections that are gone
                    // (unplugged, disconnected, or reconnected with a new
                    // generation). Live devices keep theirs, which is what
                    // makes switching back feel instant.
                    self.overviews.retain(|target, _| {
                        snapshot
                            .devices
                            .iter()
                            .any(|record| record.target() == *target)
                    });
                    if snapshot.selected != self.snapshot.selected {
                        self.loading_overview = false;
                    }
                    // A connect the user just asked for selects itself: the
                    // first device list that shows the endpoint online claims
                    // the selection, no separate 选择 click needed.
                    let pending = self
                        .pending_select
                        .as_ref()
                        .map(|(target, born)| (target.as_str(), born.elapsed()));
                    if let Some(target) = pending_select_target(pending, &snapshot) {
                        self.pending_select = None;
                        if self.snapshot.selected.as_ref() != Some(target) {
                            let serial = target.clone();
                            self.snapshot = snapshot;
                            self.send(BackendCommand::SelectDevice(Some(serial)));
                            continue;
                        }
                    }
                    let auto_select = self.auto_select_requested
                        && self.snapshot.selected.is_none()
                        && snapshot.selected.is_none()
                        && snapshot
                            .devices
                            .first()
                            .is_some_and(|record| record.descriptor.state.is_online());
                    if auto_select
                        && let Some(serial) = snapshot
                            .devices
                            .first()
                            .map(|record| &record.descriptor.serial)
                    {
                        // The next DevicesChanged carries the selection; the
                        // clone below keeps this event's state intact.
                        let serial = serial.clone();
                        self.snapshot = snapshot;
                        self.send(BackendCommand::SelectDevice(Some(serial)));
                        self.auto_select_requested = false;
                        continue;
                    }
                    let previous_target = self.selected_record().map(DeviceRecord::target);
                    self.snapshot = snapshot;
                    let target = self.selected_record().map(DeviceRecord::target);
                    self.applications.reset_for(target.clone());
                    self.processes.reset_for(target.clone());
                    self.performance.reset_for(target.clone());
                    self.layout.reset_for(target.clone());
                    self.webview.reset_for(target.clone());
                    for command in self.logcat.reset_for(target.clone()) {
                        self.send(command);
                    }
                    // The background poll delivers an unchanged snapshot
                    // every few seconds; resetting these gates on every event
                    // would drag the performance sampler down to the poll
                    // cadence. A real switch still reloads immediately.
                    if target != previous_target {
                        self.last_process_refresh = None;
                        self.last_performance_refresh = None;
                        self.last_application_load = None;
                    }
                }
                BackendEvent::OverviewLoading(target) => {
                    self.loading_overview =
                        self.selected_record().map(DeviceRecord::target).as_ref() == Some(&target);
                }
                BackendEvent::OverviewLoaded { target, overview } => {
                    let selected_target = self.selected_record().map(DeviceRecord::target);
                    if selected_target.as_ref() == Some(&target) {
                        self.loading_overview = false;
                        self.last_error = None;
                    }
                    // A result for a connection that disappeared while the
                    // task was running is not worth caching.
                    if self
                        .snapshot
                        .devices
                        .iter()
                        .any(|record| record.target() == target)
                    {
                        self.overviews.insert(target, *overview);
                    }
                }
                BackendEvent::ProcessesFailed { error, .. }
                | BackendEvent::PerformanceFailed { error, .. }
                | BackendEvent::ApplicationsFailed { error, .. }
                | BackendEvent::ApplicationDetailsFailed { error, .. }
                | BackendEvent::ApplicationActionFailed { error, .. }
                | BackendEvent::ApkInstallFailed { error, .. }
                | BackendEvent::MirrorFailed { error, .. }
                | BackendEvent::MirrorRecordingFailed { error, .. } => {
                    self.last_error = Some(error);
                }
                BackendEvent::OperationFailed(error) => {
                    self.loading_overview = false;
                    self.last_error = Some(error);
                }
                BackendEvent::ApplicationsLoaded(_) => {
                    // Dev hook: mirror a first-row click so panel screenshots
                    // include the details pane without scripted input.
                    if self.auto_select_app
                        && let Some(target) = self.applications.target.clone()
                        && let Some(package) = self
                            .applications
                            .applications
                            .first()
                            .map(|app| app.package.clone())
                    {
                        self.auto_select_app = false;
                        self.applications.selected = Some(package.clone());
                        self.send(BackendCommand::LoadApplicationDetails {
                            request_id: fadb_domain::OperationId::new(),
                            target,
                            package,
                        });
                    }
                }
                BackendEvent::ShellOpened { .. }
                | BackendEvent::ShellOutput { .. }
                | BackendEvent::ShellClosed { .. }
                | BackendEvent::ShellFailed { .. }
                | BackendEvent::ProcessesLoading(_)
                | BackendEvent::ProcessesLoaded(_)
                | BackendEvent::PerformanceLoading(_)
                | BackendEvent::PerformanceLoaded(_)
                | BackendEvent::ApplicationsLoading(_)
                | BackendEvent::ApplicationDetailsLoading { .. }
                | BackendEvent::ApplicationDetailsLoaded { .. }
                | BackendEvent::ApplicationActionStarted { .. }
                | BackendEvent::ApplicationActionCompleted { .. }
                | BackendEvent::ApplicationMetadataLoaded { .. }
                | BackendEvent::ApkInstallLoading { .. }
                | BackendEvent::ApkInstallFinished { .. }
                | BackendEvent::PairFinished { .. }
                | BackendEvent::PairFailed { .. }
                | BackendEvent::TcpIpEnabled { .. }
                | BackendEvent::TcpIpFailed { .. }
                | BackendEvent::MdnsServicesLoaded { .. }
                | BackendEvent::MdnsFailed { .. }
                | BackendEvent::MirrorStarted { .. }
                | BackendEvent::MirrorStopped { .. }
                | BackendEvent::MirrorRecordingSaved { .. }
                | BackendEvent::ScreenshotLoading { .. }
                | BackendEvent::ScreenshotCaptured { .. }
                | BackendEvent::ScreenshotFailed { .. }
                | BackendEvent::AiReady { .. }
                | BackendEvent::AiUnavailable { .. }
                | BackendEvent::AiChatCompleted { .. }
                | BackendEvent::AiChatFailed { .. }
                | BackendEvent::DirectoryLoading { .. }
                | BackendEvent::DirectoryLoaded { .. }
                | BackendEvent::DirectoryFailed { .. }
                | BackendEvent::FileTransferStarted { .. }
                | BackendEvent::FileTransferProgress { .. }
                | BackendEvent::FileTransferCompleted { .. }
                | BackendEvent::FileTransferFailed { .. }
                | BackendEvent::FileTransferCancelled { .. }
                | BackendEvent::FileMutationStarted { .. }
                | BackendEvent::FileMutationCompleted { .. }
                | BackendEvent::FileMutationFailed { .. }
                | BackendEvent::LogcatStarted { .. }
                | BackendEvent::LogcatOutput { .. }
                | BackendEvent::LogcatClosed { .. }
                | BackendEvent::LogcatFailed { .. }
                | BackendEvent::LayoutLoading { .. }
                | BackendEvent::LayoutCaptured { .. }
                | BackendEvent::LayoutFailed { .. }
                | BackendEvent::WebviewSocketsLoading { .. }
                | BackendEvent::WebviewSocketsLoaded { .. }
                | BackendEvent::WebviewPagesLoading { .. }
                | BackendEvent::WebviewPagesLoaded { .. }
                | BackendEvent::WebviewFailed { .. } => {}
            }
        }
    }

    /// Fire the once-per-launch automatic update check: a few seconds after
    /// startup, only when enabled and the last successful check is stale.
    fn maybe_auto_check_update(&mut self) {
        let stale = self.update_state.last_check_epoch.is_none_or(|secs| {
            now_epoch_secs() - secs
                >= i64::try_from(UPDATE_AUTO_CHECK_INTERVAL.as_secs()).unwrap_or(i64::MAX)
        });
        if self.update_state.auto_check
            && !self.update_state.startup_check_sent
            && self.launched_at.elapsed() >= UPDATE_STARTUP_DELAY
            && stale
        {
            self.update_state.startup_check_sent = true;
            self.update_state.status = UpdateStatus::Checking;
            self.send(BackendCommand::CheckForUpdates);
        }
    }

    /// Right-hand cell of the check-for-updates row in the settings window:
    /// progress, verdict, download controls, a release-page link, or the
    /// failure reason. A method rather than a free function because each
    /// state offers a different action (download / cancel / restart).
    fn update_status_cell(&mut self, ui: &mut egui::Ui) {
        let status = self.update_state.status.clone();
        match status {
            UpdateStatus::Idle => {}
            UpdateStatus::Checking => {
                ui.label(text(self.language, "update.checking"));
            }
            UpdateStatus::UpToDate => {
                ui.label(text(self.language, "update.up_to_date"));
            }
            UpdateStatus::Available(info) => {
                // Grid cells are already left-to-right and vertically
                // centered, so the text and the actions can be added directly
                // to the cell; wrapping them in `horizontal` would sink them
                // a few px below the left column (see the theme row above).
                ui.label(format!(
                    "{} v{}",
                    text(self.language, "update.available"),
                    info.version
                ));
                // Platforms (or releases) without a matching binary only get
                // the release page; with one, offer the in-app download.
                if info.asset_url.is_some()
                    && ui.button(text(self.language, "update.download")).clicked()
                {
                    self.update_state.status = UpdateStatus::Downloading {
                        info: info.clone(),
                        received: 0,
                        total: info.asset_size,
                    };
                    self.send(BackendCommand::DownloadUpdate(info.clone()));
                }
                if ui
                    .button(text(self.language, "update.open_releases"))
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(info.url.clone()));
                }
            }
            UpdateStatus::Downloading {
                info,
                received,
                total,
            } => {
                // Indeterminate when the server skipped Content-Length.
                #[allow(clippy::cast_precision_loss)] // ratios only need a few digits
                let (value, indeterminate) = match total {
                    Some(total) if total > 0 => (received as f32 / total as f32, false),
                    _ => (0.0, true),
                };
                ui.add(
                    egui::ProgressBar::new(value)
                        .animate(indeterminate)
                        .desired_width(160.0),
                );
                if ui
                    .button(text(self.language, "update.cancel_download"))
                    .clicked()
                {
                    self.update_state.status = UpdateStatus::Available(info);
                    self.send(BackendCommand::CancelUpdateDownload);
                }
            }
            UpdateStatus::Downloaded => {
                // A successful swap never returns: the new process took over.
                if ui.button(text(self.language, "update.restart")).clicked()
                    && let Err(detail) = apply_pending_update()
                {
                    self.update_state.status = UpdateStatus::Failed {
                        message_key: "update.download_failed",
                        detail,
                        hint_key: "update.download_failed_hint",
                    };
                }
            }
            UpdateStatus::Failed {
                message_key,
                detail,
                hint_key,
            } => {
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!(
                        "{} ({detail})",
                        text(self.language, message_key)
                    )));
                    ui.small(text(self.language, hint_key));
                });
            }
        }
    }

    fn selected_record(&self) -> Option<&DeviceRecord> {
        let selected = self.snapshot.selected.as_ref()?;
        self.snapshot
            .devices
            .iter()
            .find(|record| &record.descriptor.serial == selected)
    }

    /// The directory screenshots are written to. An empty setting keeps the
    /// historical default next to the working directory; a configured value
    /// is used as-is (relative paths resolve against the working directory).
    fn resolved_screenshot_directory(&self) -> std::path::PathBuf {
        resolve_screenshot_directory(&self.screenshot_directory)
    }

    fn send(&mut self, command: BackendCommand) {
        if let Err(error) = self.runtime.try_send(command) {
            self.last_error = Some(error);
        }
    }

    fn endpoint_from_inputs(&self) -> Result<AdbEndpoint, BridgeError> {
        let port = self
            .endpoint_port
            .trim()
            .parse::<u16>()
            .map_err(|_| BridgeError::invalid_input("adb.endpoint.port_invalid"))?;
        AdbEndpoint::new(self.endpoint_host.clone(), port)
    }

    fn connect_endpoint(&mut self, endpoint: AdbEndpoint) {
        endpoint.host().clone_into(&mut self.endpoint_host);
        self.endpoint_port = endpoint.port().to_string();
        self.connecting_endpoint = Some(endpoint.clone());
        self.pending_select = Some((endpoint.to_string(), Instant::now()));
        self.send(BackendCommand::ConnectDevice(endpoint));
    }

    fn remember_endpoint(&mut self, endpoint: AdbEndpoint) {
        remember_endpoint(&mut self.recent_endpoints, endpoint);
    }

    /// The window controls (— □ ✕) plus the language/theme toggles, anchored
    /// at the right end of the title bar.
    fn top_bar_controls(&mut self, ui: &mut egui::Ui, context: &egui::Context) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Window controls, rightmost first. The close button turns
            // Windows-style red on hover.
            let bar_height = ui.available_height().max(18.0);
            // Glyphs stay out of the Dingbats block (✕/❐ render as tofu with
            // the bundled fonts); × and ▣ exist in both Ubuntu Light and the
            // CJK fallback font.
            if close_button(ui, text(self.language, "win_close"), bar_height).clicked() {
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
            let (restore_label, restore_tip) = if maximized {
                ("▣", text(self.language, "win_restore"))
            } else {
                ("□", text(self.language, "win_maximize"))
            };
            if caption_button(ui, restore_label, restore_tip, bar_height).clicked() {
                context.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            if caption_button(ui, "—", text(self.language, "win_minimize"), bar_height).clicked()
            {
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            ui.add_space(6.0);

            // Settings live in their own window (theme, language, ADB info,
            // about) behind one gear button.
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("⚙").size(14.0))
                        .selected(self.windows.settings),
                )
                .on_hover_text(text(self.language, "settings"))
                .clicked()
            {
                self.windows.settings = !self.windows.settings;
            }
        });
    }

    /// The settings window: grouped rows for appearance, ADB info and about,
    /// opened from the gear button in the top bar.
    #[allow(clippy::too_many_lines)]
    fn settings_window(&mut self, context: &egui::Context) {
        let mut open = self.windows.settings;
        egui::Window::new(text(self.language, "settings"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(context, |ui| {
                ui.set_min_width(320.0);

                ui.label(egui::RichText::new(text(self.language, "appearance")).strong());
                ui.add_space(4.0);
                // The three section grids share min_col_width so their second
                // column starts at the same x; without it each grid sizes the
                // label column to its own widest label and the rows visibly
                // stagger across sections.
                egui::Grid::new("settings-appearance")
                    .num_columns(2)
                    .min_col_width(80.0)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(text(self.language, "theme"));
                        // Grid cells are already left-to-right and vertically
                        // centered, so widgets can be added directly; wrapping
                        // them in `horizontal` would reserve an interact-sized
                        // row first and sink the text a few px below the left
                        // column.
                        if ui
                            .selectable_label(!self.dark_mode, text(self.language, "light"))
                            .clicked()
                            && self.dark_mode
                        {
                            self.dark_mode = false;
                            context.set_theme(egui::ThemePreference::Light);
                        }
                        if ui
                            .selectable_label(self.dark_mode, text(self.language, "dark"))
                            .clicked()
                            && !self.dark_mode
                        {
                            self.dark_mode = true;
                            context.set_theme(egui::ThemePreference::Dark);
                        }
                        ui.end_row();

                        ui.label(text(self.language, "language"));
                        let is_chinese = self.language == Language::Chinese;
                        if ui.selectable_label(is_chinese, "中文").clicked() && !is_chinese {
                            self.language = Language::Chinese;
                        }
                        if ui.selectable_label(!is_chinese, "English").clicked() && is_chinese {
                            self.language = Language::English;
                        }
                        ui.end_row();
                    });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                ui.label(egui::RichText::new("ADB").strong());
                ui.add_space(4.0);
                self.settings_adb_grid(ui);
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                ui.label(egui::RichText::new(text(self.language, "shell")).strong());
                ui.add_space(4.0);
                egui::Grid::new("settings-terminal")
                    .num_columns(2)
                    .min_col_width(80.0)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(text(self.language, "settings.auto_connect_terminal"));
                        ui.checkbox(&mut self.terminal_auto_connect, "");
                        ui.end_row();
                    });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                ui.label(egui::RichText::new(text(self.language, "files")).strong());
                ui.add_space(4.0);
                egui::Grid::new("settings-files")
                    .num_columns(2)
                    .min_col_width(80.0)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(text(self.language, "settings.file_size_unit"));
                        egui::ComboBox::from_id_salt("settings-file-size-unit")
                            .selected_text(self.file_size_unit.symbol())
                            .show_ui(ui, |ui| {
                                for unit in files::FileSizeUnit::ALL {
                                    ui.selectable_value(
                                        &mut self.file_size_unit,
                                        unit,
                                        unit.symbol(),
                                    );
                                }
                            });
                        ui.end_row();
                    });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                ui.label(egui::RichText::new(text(self.language, "screenshot")).strong());
                ui.add_space(4.0);
                egui::Grid::new("settings-screenshot")
                    .num_columns(2)
                    .min_col_width(80.0)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(text(self.language, "settings.screenshot_directory"));
                        let directory = self.resolved_screenshot_directory();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.screenshot_directory)
                                    .desired_width(230.0)
                                    .hint_text(directory.display().to_string()),
                            );
                            if ui
                                .button(text(self.language, "screenshot_open_directory"))
                                .clicked()
                                && let Err(error) = screenshot::open_directory(&directory)
                            {
                                self.last_error = Some(BridgeError::new(
                                    fadb_domain::ErrorCode::Internal,
                                    "screenshot.open_directory_failed",
                                    error.to_string(),
                                ));
                            }
                        });
                        ui.end_row();
                    });
                ui.label(
                    RichText::new(text(self.language, "settings.screenshot_directory_hint"))
                        .small()
                        .weak(),
                );
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                ui.label(egui::RichText::new(text(self.language, "about")).strong());
                ui.add_space(4.0);
                egui::Grid::new("settings-about")
                    .num_columns(2)
                    .min_col_width(80.0)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(concat!("Fadb v", env!("CARGO_PKG_VERSION")));
                        ui.horizontal(|ui| {
                            ui.hyperlink_to("GitHub", "https://github.com/yeqing17/fadb");
                            ui.hyperlink_to("Gitee", "https://gitee.com/yeqing_17/fadb");
                        });
                        ui.end_row();
                        // No re-entry while a download is in flight or already
                        // staged: a fresh check would clobber the state.
                        let update_busy = matches!(
                            self.update_state.status,
                            UpdateStatus::Downloading { .. } | UpdateStatus::Downloaded
                        );
                        if ui
                            .add_enabled(
                                !update_busy,
                                egui::Button::new(text(self.language, "settings.check_updates")),
                            )
                            .clicked()
                        {
                            self.update_state.status = UpdateStatus::Checking;
                            self.send(BackendCommand::CheckForUpdates);
                        }
                        self.update_status_cell(ui);
                        ui.end_row();
                        ui.checkbox(
                            &mut self.update_state.auto_check,
                            text(self.language, "settings.auto_check_updates"),
                        );
                        ui.end_row();
                    });
            });
        self.windows.settings = open;
    }

    /// The ADB section of the settings window: detection state, the details
    /// toggle and the official download entry.
    fn settings_adb_grid(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("settings-adb")
            .num_columns(2)
            .min_col_width(80.0)
            .spacing([24.0, 6.0])
            .show(ui, |ui| {
                ui.label(text(self.language, "diagnostics"));
                ui.label(
                    self.adb_path
                        .as_deref()
                        .unwrap_or(text(self.language, "unknown")),
                );
                // Toggle: click once to expand the ADB details window,
                // click again to close it.
                let label = if self.windows.diagnostics {
                    text(self.language, "hide")
                } else {
                    text(self.language, "details")
                };
                if ui.button(label).clicked() {
                    self.windows.diagnostics = !self.windows.diagnostics;
                }
                ui.end_row();
                // The download entry lives here too: someone without adb
                // should not have to open the details window to learn where
                // to get it.
                ui.label(text(self.language, "adb_download"));
                if ui
                    .button(text(self.language, "adb_download_link"))
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(adb_download_url(self.language)));
                }
                ui.end_row();
            });
    }

    /// The top bar doubles as the window's title bar: the window is
    /// undecorated, so dragging it moves the window, double-clicking toggles
    /// maximize, and the window controls (— □ ✕) live at its right end.
    #[allow(clippy::too_many_lines)]
    fn top_bar(&mut self, context: &egui::Context) {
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
                        self.brand_with_slogan(ui);
                        let spent = ui.cursor().left() - content_left;
                        ui.add_space(
                            (NAVIGATION_WIDTH - f32::from(TOP_BAR_MARGIN_X) - spent).max(0.0),
                        );

                        let selected_text = self.selected_record().map_or_else(
                            || text(self.language, "select_device").to_owned(),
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
                                            self.snapshot.selected.is_none(),
                                            text(self.language, "select_device"),
                                        )
                                        .clicked()
                                    {
                                        self.send(BackendCommand::SelectDevice(None));
                                    }
                                    let devices = self.snapshot.devices.clone();
                                    for record in devices {
                                        let serial = record.descriptor.serial.clone();
                                        let is_selected =
                                            self.snapshot.selected.as_ref() == Some(&serial);
                                        let (state_label, _) = device_state_style(
                                            self.language,
                                            record.descriptor.state,
                                        );
                                        let label = format!(
                                            "{} · {state_label} · {serial}",
                                            record.descriptor.display_name()
                                        );
                                        if ui.selectable_label(is_selected, label).clicked() {
                                            self.send(BackendCommand::SelectDevice(Some(serial)));
                                        }
                                    }
                                });
                        });
                        let refresh_response = ui.button(text(self.language, "refresh"));
                        if refresh_response.clicked() {
                            self.send(BackendCommand::RefreshDevices);
                            if let Some(serial) = self.snapshot.selected.clone() {
                                self.send(BackendCommand::LoadOverview(serial));
                            }
                        }
                        // Toggle buttons: a second click closes the window
                        // again, and the highlighted state mirrors it.
                        window_toggle_button(
                            ui,
                            text(self.language, "device_manager"),
                            &mut self.windows.devices,
                        );
                        if ui
                            .add(
                                egui::Button::new(text(self.language, "assistant"))
                                    .selected(self.assistant_open),
                            )
                            .clicked()
                        {
                            self.assistant_open = !self.assistant_open;
                        }

                        ui.add_space(10.0);
                        self.top_bar_controls(ui, context);
                    });
                });
        });
    }

    /// Logo plus app name; hovering the logo for a while reveals the project
    /// slogan as an easter egg.
    fn brand_with_slogan(&mut self, ui: &mut egui::Ui) {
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
                    self.brand_contents(ui);
                });
            },
        );
    }

    fn brand_contents(&mut self, ui: &mut egui::Ui) {
        let logo_response = logo(ui, 22.0);
        // Pure geometry: widget hover can be swallowed by the title-bar drag
        // zone registered over this area, a rect test cannot. Wall-clock
        // timing, because egui's smoothed frame delta under-counts when the
        // app wakes up from an idle state.
        if ui.rect_contains_pointer(logo_response.rect) {
            let hovering_since = self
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
            self.logo_hover_started = None;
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

    fn side_bar(&mut self, context: &egui::Context) {
        let collapsed = self.navigation_collapsed;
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
                        text(self.language, "navigation_expand")
                    } else {
                        text(self.language, "navigation_collapse")
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), 24.0],
                            egui::Button::new(RichText::new(toggle).size(12.0)),
                        )
                        .on_hover_text(toggle_tip)
                        .clicked()
                    {
                        self.navigation_collapsed = !collapsed;
                    }
                    ui.add_space(4.0);
                    for panel_kind in Panel::ALL {
                        let selected = self.active_panel == panel_kind;
                        if collapsed {
                            // Icon-only rail: the tooltip carries the name.
                            let response = ui
                                .add_sized(
                                    [ui.available_width(), 32.0],
                                    egui::Button::new(RichText::new(panel_kind.icon()).size(15.0))
                                        .selected(selected),
                                )
                                .on_hover_text(text(self.language, panel_kind.key()));
                            if response.clicked() {
                                self.active_panel = panel_kind;
                            }
                        } else {
                            let label =
                                RichText::new(text(self.language, panel_kind.key())).size(13.5);
                            if ui
                                .add_sized(
                                    [ui.available_width(), 28.0],
                                    egui::Button::new(label).selected(selected),
                                )
                                .clicked()
                            {
                                self.active_panel = panel_kind;
                            }
                        }
                    }
                });
        });
    }

    /// APK drag & drop: while an APK hovers the window a highlight is drawn
    /// over everything; dropping it jumps to the applications panel and
    /// installs it on the selected device. Anywhere in the window works —
    /// the drop target is the app, not one panel.
    fn handle_apk_drop(&mut self, context: &egui::Context) {
        let (hovered, dropped) = context.input(|input| {
            (
                input.raw.hovered_files.clone(),
                input.raw.dropped_files.clone(),
            )
        });
        if let Some(hovered_apk) = hovered
            .iter()
            .find(|file| is_apk_path(file.path.as_deref()))
        {
            // A stationary hover stops the input events that drive repaints,
            // but the overlay needs a repaint to stay (and then to vanish).
            context.request_repaint_after(Duration::from_millis(120));
            let name = hovered_apk
                .path
                .as_deref()
                .and_then(|path| path.file_name())
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            self.draw_drop_overlay(context, &name);
        }
        let Some(apk) = dropped.iter().find_map(|file| {
            is_apk_path(file.path.as_deref())
                .then(|| file.path.clone())
                .flatten()
        }) else {
            return;
        };
        if self.applications.install_in_progress() {
            return; // one install at a time; the panel already shows it
        }
        let Some(record) = self.selected_record() else {
            self.last_error = Some(BridgeError::invalid_input("applications.drop_needs_device"));
            return;
        };
        let target = record.target();
        self.active_panel = Panel::Applications;
        let command = self.applications.begin_install(target, apk);
        self.send(command);
    }

    /// Full-window highlight shown while an APK hovers the window, painted
    /// straight onto the foreground layer so it sits above every panel.
    fn draw_drop_overlay(&self, context: &egui::Context, file_name: &str) {
        let bounds = context.content_rect();
        let painter = egui::Painter::new(
            context.clone(),
            egui::LayerId::new(egui::Order::Foreground, egui::Id::new("apk-drop-overlay")),
            bounds,
        );
        let rect = bounds.shrink(20.0);
        let palette = theme::palette(self.dark_mode);
        painter.rect_filled(
            rect,
            16.0,
            Color32::from_rgba_unmultiplied(
                theme::ACCENT.r(),
                theme::ACCENT.g(),
                theme::ACCENT.b(),
                36,
            ),
        );
        painter.rect_stroke(
            rect,
            16.0,
            Stroke::new(2.0, theme::ACCENT),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text(self.language, "applications_drop_install"),
            egui::FontId::proportional(24.0),
            palette.on_accent,
        );
        if !file_name.is_empty() {
            painter.text(
                rect.center() + egui::vec2(0.0, 30.0),
                egui::Align2::CENTER_CENTER,
                file_name,
                egui::FontId::proportional(13.0),
                context.style().visuals.text_color(),
            );
        }
    }

    /// The error card above the panel content. Errors can stay actionable for
    /// a while (a device that timed out, a missing permission), so the card
    /// carries its own close button instead of becoming permanent chrome.
    fn error_card(&mut self, ui: &mut egui::Ui) {
        let mut dismiss = false;
        if let Some(error) = &self.last_error {
            let palette = theme::palette(ui.visuals().dark_mode);
            egui::Frame::new()
                .fill(palette.danger_fill)
                .stroke(egui::Stroke::new(1.0, palette.danger_stroke))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(error_title(self.language, error)).strong());
                        if ui
                            .add(egui::Button::new("×").small().frame(false))
                            .on_hover_text(text(self.language, "close"))
                            .clicked()
                        {
                            dismiss = true;
                        }
                    });
                    ui.label(&error.detail);
                    if let Some(hint) = error_hint(self.language, error) {
                        ui.small(hint);
                    }
                });
            ui.add_space(10.0);
        }
        if dismiss {
            self.last_error = None;
        }
    }

    fn central_panel(&mut self, context: &egui::Context) {
        self.refresh_live_panels(context);
        // The content area is the darkest layer so the surrounding panels and
        // cards read as raised surfaces against it.
        let central_fill = theme::palette(context.theme() == egui::Theme::Dark).central_fill;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(central_fill)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(context, |ui| {
                self.error_card(ui);

                let selected = self.selected_record().cloned();
                let commands = match self.active_panel {
                    Panel::Overview => {
                        let overview = selected
                            .as_ref()
                            .and_then(|record| self.overviews.get(&record.target()));
                        let copied = overview::show(
                            ui,
                            self.language,
                            selected.as_ref(),
                            overview,
                            self.loading_overview,
                        );
                        if let Some(value) = copied {
                            ui.ctx().copy_text(value.clone());
                            self.toast = Some(Toast {
                                text: format!("{} {value}", text(self.language, "copied")),
                                born: Instant::now(),
                                lifetime: TOAST_LIFETIME,
                            });
                        }
                        Vec::new()
                    }
                    Panel::Shell => {
                        let mut commands = shell::show(
                            ui,
                            context,
                            self.language,
                            selected.as_ref(),
                            &mut self.shell,
                        );
                        // The connect-on-open toggle lives in the settings
                        // window; most sessions are a single device, so the
                        // extra click buys nothing.
                        if self.terminal_auto_connect
                            && let Some(command) = self.shell.auto_connect(selected.as_ref())
                        {
                            commands.push(command);
                        }
                        commands
                    }
                    Panel::Screenshot => {
                        let directory = self.resolved_screenshot_directory();
                        screenshot::show(
                            ui,
                            self.language,
                            selected.as_ref(),
                            &mut self.screenshot,
                            &directory,
                        )
                    }
                    Panel::Files => files::show(
                        ui,
                        self.language,
                        &mut self.files,
                        self.file_size_unit,
                        selected.as_ref().map(DeviceRecord::target).as_ref(),
                    ),
                    Panel::Applications => {
                        applications::show(ui, self.language, &mut self.applications)
                    }
                    Panel::Processes => processes::show(ui, self.language, &mut self.processes),
                    Panel::Performance => {
                        performance::show(ui, self.language, &mut self.performance)
                    }
                    Panel::Logcat => logcat::show(ui, self.language, &mut self.logcat),
                    Panel::Layout => layout::show(ui, self.language, &mut self.layout),
                    Panel::WebView => webview::show(ui, self.language, &mut self.webview),
                    Panel::Mirror => mirror::show(
                        ui,
                        self.language,
                        context,
                        &mut self.mirror,
                        &self.mirror_frames,
                        selected.as_ref().map(DeviceRecord::target).as_ref(),
                    ),
                };
                for command in commands {
                    self.send(command);
                }
                show_toast(ui, &mut self.toast);
            });
    }

    fn refresh_live_panels(&mut self, context: &egui::Context) {
        let target = self
            .selected_record()
            .filter(|record| record.descriptor.state.is_online())
            .map(DeviceRecord::target);
        self.applications.reset_for(target.clone());
        self.processes.reset_for(target.clone());
        self.performance.reset_for(target.clone());
        self.layout.reset_for(target.clone());
        self.webview.reset_for(target.clone());
        for command in self.logcat.reset_for(target.clone()) {
            self.send(command);
        }
        let now = Instant::now();
        let target_online = target.is_some();
        if self.active_panel == Panel::Applications {
            // The list is a snapshot, not a live feed: fetch it once per
            // visit (only while empty), retrying at most every 5 seconds so
            // a failed load does not spin.
            if let Some(target) = target.clone()
                && !self.applications.loading
                && self.applications.applications.is_empty()
                && self
                    .last_application_load
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(5))
            {
                self.last_application_load = Some(now);
                self.send(BackendCommand::LoadApplications(target));
            }
        }
        if self.active_panel == Panel::Processes {
            context.request_repaint_after(Duration::from_millis(250));
            if let Some(target) = target.clone()
                && !self.processes.loading
                && self
                    .last_process_refresh
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(3))
            {
                self.last_process_refresh = Some(now);
                self.send(BackendCommand::LoadProcesses(target));
            }
        }
        if self.active_panel == Panel::Performance {
            context.request_repaint_after(Duration::from_millis(250));
            if let Some(target) = target
                && !self.performance.paused
                && !self.performance.loading
                && self.last_performance_refresh.is_none_or(|last| {
                    now.duration_since(last) >= Duration::from_millis(PERFORMANCE_POLL_MILLIS)
                })
            {
                self.last_performance_refresh = Some(now);
                self.send(BackendCommand::LoadPerformance(target));
            }
        }
        if self.active_panel == Panel::Logcat {
            // The stream buffers even while hidden; this only (re)opens it.
            for command in logcat::auto_start(&mut self.logcat, target_online) {
                self.send(command);
            }
        }
        if self.active_panel == Panel::Layout
            && let Some(command) = layout::auto_capture(&mut self.layout, target_online)
        {
            self.send(command);
        }
        if self.active_panel == Panel::WebView
            && let Some(command) = webview::auto_refresh(&mut self.webview, target_online)
        {
            self.send(command);
        }
        if self.active_panel == Panel::Mirror {
            let target = self.selected_record().map(DeviceRecord::target);
            for command in mirror::auto(&mut self.mirror, target.as_ref()) {
                self.send(command);
            }
        }
    }

    /// The assistant dock: a resizable panel on the right of the main window.
    ///
    /// Rendered in-window on purpose. A separate OS viewport (tried before)
    /// fights the platform's window management: creation flashes, a duplicate
    /// Alt+Tab/taskbar entry, and ownership hacks to glue the two windows
    /// together. An in-window dock has none of those failure modes and is
    /// truly one surface with the rest of the app.
    fn assistant_dock(&mut self, context: &egui::Context) {
        let language = self.language;
        let assistant = &mut self.assistant;
        let mut commands = Vec::new();
        egui::SidePanel::right("assistant-dock")
            .resizable(true)
            .default_width(340.0)
            .width_range(280.0..=640.0)
            .show(context, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        commands = assistant::show(ui, language, assistant);
                    });
            });
        if self.assistant.close_requested {
            self.assistant_open = false;
            self.assistant.close_requested = false;
        }
        for command in commands {
            self.send(command);
        }
    }

    fn ai_settings_window(&mut self, context: &egui::Context) {
        let mut open = self.windows.ai_settings;
        egui::Window::new(text(self.language, "ai_settings"))
            .open(&mut open)
            .default_width(440.0)
            .show(context, |ui| {
                ui.small(text(self.language, "ai_settings_hint"));
                ui.add_space(8.0);
                egui::Grid::new("ai-settings-grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(text(self.language, "ai_endpoint"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.endpoint)
                                .desired_width(280.0)
                                .hint_text("https://api.openai.com/v1"),
                        );
                        ui.end_row();
                        ui.label(text(self.language, "ai_model_name"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.model)
                                .desired_width(280.0)
                                .hint_text("gpt-4o-mini / deepseek-chat / glm-4.6"),
                        );
                        ui.end_row();
                        ui.label(text(self.language, "ai_api_key"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.api_key)
                                .desired_width(280.0)
                                .password(true),
                        );
                        ui.end_row();
                        ui.label(text(self.language, "ai_timeout_seconds"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.ai_form.timeout)
                                .desired_width(80.0)
                                .hint_text("30"),
                        );
                        ui.end_row();
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let save = egui::Button::new(
                        RichText::new(text(self.language, "ai_save"))
                            .strong()
                            .color(theme::palette(ui.visuals().dark_mode).on_accent),
                    )
                    .fill(theme::ACCENT)
                    .corner_radius(8.0);
                    if ui.add(save).clicked() {
                        match self.ai_form.to_settings() {
                            Some(settings) => {
                                self.send(BackendCommand::ConfigureAi(Some(settings)));
                            }
                            None => {
                                self.last_error =
                                    Some(BridgeError::invalid_input("ai.settings_invalid"));
                            }
                        }
                    }
                    if ui.button(text(self.language, "ai_disable")).clicked() {
                        self.send(BackendCommand::ConfigureAi(None));
                    }
                });
            });
        self.windows.ai_settings = open;
    }

    #[allow(clippy::too_many_lines)]
    fn device_manager(&mut self, context: &egui::Context) {
        let mut open = self.windows.devices;
        egui::Window::new(text(self.language, "device_manager"))
            .open(&mut open)
            .default_size([760.0, 520.0])
            // The window scrolls as a whole: with several devices, wireless
            // discovery results and remembered endpoints the content easily
            // outgrows a phone-sized window.
            .vscroll(true)
            .show(context, |ui| {
                ui.heading(text(self.language, "connect_android"));
                ui.horizontal(|ui| {
                    ui.label(text(self.language, "ip_host"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.endpoint_host)
                            .desired_width(220.0)
                            .hint_text("192.168.1.20"),
                    );
                    ui.label(text(self.language, "port"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.endpoint_port)
                            .desired_width(80.0)
                            .hint_text("5555"),
                    );
                    let connecting = self.connecting_endpoint.is_some();
                    if ui
                        .add_enabled(
                            !connecting,
                            egui::Button::new(text(self.language, "connect")),
                        )
                        .clicked()
                    {
                        match self.endpoint_from_inputs() {
                            Ok(endpoint) => self.connect_endpoint(endpoint),
                            Err(error) => self.last_error = Some(error),
                        }
                    }
                });
                if let Some(endpoint) = &self.connecting_endpoint {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("{} {endpoint}…", text(self.language, "connecting")));
                    });
                }
                // Wireless debugging: pairing, tcpip mode, mDNS discovery.
                let selected_serial = self.snapshot.selected.clone();
                let (wireless_commands, wireless_connect) = wireless::show(
                    ui,
                    self.language,
                    &mut self.wireless,
                    selected_serial.as_ref(),
                );
                for command in wireless_commands {
                    self.send(command);
                }
                if let Some(endpoint) = wireless_connect {
                    self.connect_endpoint(endpoint);
                }
                if !self.recent_endpoints.is_empty() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(text(self.language, "recent_network_devices"));
                        ui.label(
                            RichText::new(text(self.language, "recent_endpoint_hint"))
                                .small()
                                .weak(),
                        );
                    });
                    let recent = self.recent_endpoints.clone();
                    for known in recent {
                        ui.horizontal(|ui| {
                            ui.label(known.endpoint.to_string());
                            if ui
                                .add_enabled(
                                    self.connecting_endpoint.is_none(),
                                    egui::Button::new(text(self.language, "connect")),
                                )
                                .clicked()
                            {
                                self.connect_endpoint(known.endpoint.clone());
                            }
                            let toggle = if known.pinned {
                                text(self.language, "endpoint_unkeep")
                            } else {
                                text(self.language, "endpoint_keep")
                            };
                            if ui
                                .add(egui::Button::new(toggle).selected(known.pinned))
                                .on_hover_text(text(self.language, "endpoint_keep_hint"))
                                .clicked()
                                && let Some(entry) = self
                                    .recent_endpoints
                                    .iter_mut()
                                    .find(|entry| entry.endpoint == known.endpoint)
                            {
                                entry.pinned = !entry.pinned;
                            }
                            if ui.button(text(self.language, "forget")).clicked() {
                                self.recent_endpoints
                                    .retain(|entry| entry.endpoint != known.endpoint);
                            }
                        });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.heading(text(self.language, "connected_devices"));
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button(text(self.language, "refresh")).clicked() {
                                self.send(BackendCommand::RefreshDevices);
                                if let Some(serial) = self.snapshot.selected.clone() {
                                    self.send(BackendCommand::LoadOverview(serial));
                                }
                            }
                        },
                    );
                });
                ui.label(
                    RichText::new(text(self.language, "devices_auto_refresh"))
                        .small()
                        .weak(),
                );
                ui.add_space(4.0);
                if self.snapshot.devices.is_empty() {
                    ui.label(text(self.language, "no_device"));
                } else {
                    let devices = self.snapshot.devices.clone();
                    let selected = self.snapshot.selected.clone();
                    let mut select = None;
                    let mut disconnect = None;
                    for record in &devices {
                        let is_selected =
                            selected.as_ref() == Some(&record.descriptor.serial);
                        match device_row(ui, self.language, record, is_selected) {
                            Some(DeviceRowAction::Select(serial)) => select = Some(serial),
                            Some(DeviceRowAction::Disconnect(endpoint)) => {
                                disconnect = Some(endpoint);
                            }
                            None => {}
                        }
                    }
                    if let Some(serial) = select {
                        self.send(BackendCommand::SelectDevice(Some(serial)));
                    }
                    if let Some(endpoint) = disconnect {
                        self.send(BackendCommand::DisconnectDevice(endpoint));
                    }
                }
            });
        self.windows.devices = open;
    }

    fn diagnostics(&mut self, context: &egui::Context) {
        let mut open = self.windows.diagnostics;
        egui::Window::new(text(self.language, "diagnostics"))
            .open(&mut open)
            .default_width(620.0)
            .show(context, |ui| {
                ui.strong(text(self.language, "adb_executable"));
                ui.label(
                    self.adb_path
                        .as_deref()
                        .unwrap_or(text(self.language, "adb_not_available")),
                );
                // Shown regardless of detection state: the natural next step
                // after "not detected" is to go get it.
                ui.horizontal(|ui| {
                    theme::button_aligned_label(ui, text(self.language, "adb_download"));
                    if ui
                        .button(text(self.language, "adb_download_link"))
                        .clicked()
                    {
                        ui.ctx()
                            .open_url(egui::OpenUrl::new_tab(adb_download_url(self.language)));
                    }
                });
                ui.add_space(8.0);
                ui.strong(text(self.language, "version"));
                ui.label(
                    self.adb_version
                        .as_deref()
                        .unwrap_or(text(self.language, "unknown")),
                );
                ui.add_space(8.0);
                ui.label(format!(
                    "{}: {}",
                    text(self.language, "detected_devices"),
                    self.snapshot.devices.len()
                ));
                ui.small(text(self.language, "adb_env_hint"));
            });
        self.windows.diagnostics = open;
    }
}

impl eframe::App for FadbApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        heal_window_size(context);
        self.process_events();
        self.maybe_auto_check_update();
        self.handle_apk_drop(context);
        if let Some(command) = self
            .files
            .reconcile_target(self.selected_record().map(DeviceRecord::target))
        {
            self.send(command);
        }
        if self.assistant.open_settings {
            self.windows.ai_settings = true;
            self.assistant.open_settings = false;
        }
        handle_window_resize(context, &mut self.resize_sent);
        self.top_bar(context);
        self.side_bar(context);
        if self.assistant_open {
            self.assistant_dock(context);
        }
        self.central_panel(context);
        if self.windows.devices {
            for command in wireless::auto(&mut self.wireless) {
                self.send(command);
            }
            self.device_manager(context);
        }
        if self.windows.ai_settings {
            self.ai_settings_window(context);
        }
        if self.windows.diagnostics {
            self.diagnostics(context);
        }
        if self.windows.settings {
            self.settings_window(context);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(
            NAVIGATION_COLLAPSED_STORAGE_KEY,
            if self.navigation_collapsed {
                "1".to_owned()
            } else {
                "0".to_owned()
            },
        );
        storage.set_string(
            TERMINAL_AUTO_CONNECT_STORAGE_KEY,
            if self.terminal_auto_connect {
                "1".to_owned()
            } else {
                "0".to_owned()
            },
        );
        storage.set_string(
            FILE_SIZE_UNIT_STORAGE_KEY,
            self.file_size_unit.symbol().to_owned(),
        );
        storage.set_string(
            SCREENSHOT_DIRECTORY_STORAGE_KEY,
            self.screenshot_directory.clone(),
        );
        // Only pinned endpoints survive a restart; the others are deliberate
        // session state (DHCP addresses that would otherwise accumulate).
        let kept: Vec<_> = self
            .recent_endpoints
            .iter()
            .filter(|known| known.pinned)
            .cloned()
            .collect();
        if let Ok(serialized) = serde_json::to_string(&kept) {
            storage.set_string(RECENT_ENDPOINTS_STORAGE_KEY, serialized);
        }
        // Persist the form as-is when it describes a usable provider; store an
        // empty document otherwise so a cleared form is not resurrected.
        let ai = self.ai_form.to_settings().unwrap_or_default();
        if let Ok(serialized) = serde_json::to_string(&ai) {
            storage.set_string(AI_SETTINGS_STORAGE_KEY, serialized);
        }
        // Quick commands save as-is (an emptied list stays empty); only
        // sendable entries are worth round-tripping.
        let sendable: Vec<_> = self
            .shell
            .quick_commands
            .commands
            .iter()
            .filter(|command| command.is_sendable())
            .cloned()
            .collect();
        if let Ok(serialized) = serde_json::to_string(&sendable) {
            storage.set_string(QUICK_COMMANDS_STORAGE_KEY, serialized);
        }
        if let Ok(serialized) = serde_json::to_string(&UpdatePrefs {
            auto_check: self.update_state.auto_check,
            last_check_epoch: self.update_state.last_check_epoch,
        }) {
            storage.set_string(UPDATE_CHECK_STORAGE_KEY, serialized);
        }
    }
}

fn load_quick_commands(storage: Option<&dyn eframe::Storage>) -> QuickCommandStore {
    let Some(serialized) =
        storage.and_then(|storage| storage.get_string(QUICK_COMMANDS_STORAGE_KEY))
    else {
        return QuickCommandStore::default();
    };
    // A stored (possibly emptied) list always wins over the seed defaults;
    // only unreadable data falls back to them.
    match serde_json::from_str::<Vec<QuickCommand>>(&serialized) {
        Ok(commands) => QuickCommandStore {
            commands,
            ..QuickCommandStore::default()
        },
        Err(error) => {
            tracing::warn!(%error, "stored quick commands were unreadable; using defaults");
            QuickCommandStore::default()
        }
    }
}

/// Resolves the persisted screenshot directory setting. An empty (or blank)
/// value keeps the historical `<working directory>/screenshots` default.
fn resolve_screenshot_directory(configured: &str) -> std::path::PathBuf {
    let configured = configured.trim();
    if configured.is_empty() {
        std::env::current_dir()
            .unwrap_or_default()
            .join("screenshots")
    } else {
        std::path::PathBuf::from(configured)
    }
}

fn load_recent_endpoints(storage: Option<&dyn eframe::Storage>) -> Vec<RememberedEndpoint> {
    let Some(serialized) =
        storage.and_then(|storage| storage.get_string(RECENT_ENDPOINTS_STORAGE_KEY))
    else {
        return Vec::new();
    };
    // The serde default reads the legacy bare-endpoint array too; those
    // entries arrive unpinned and are filtered out, so an old build's
    // history does not turn into permanent state.
    serde_json::from_str::<Vec<RememberedEndpoint>>(&serialized)
        .unwrap_or_default()
        .into_iter()
        .filter(|known| known.pinned)
        .filter_map(|known| {
            AdbEndpoint::new(known.endpoint.host(), known.endpoint.port())
                .ok()
                .map(|endpoint| RememberedEndpoint {
                    endpoint,
                    pinned: true,
                })
        })
        .take(MAX_RECENT_ENDPOINTS)
        .collect()
}

/// Records a successful endpoint, keeping any pin the user set on it before.
fn remember_endpoint(recent: &mut Vec<RememberedEndpoint>, endpoint: AdbEndpoint) {
    let pinned = recent
        .iter()
        .find(|known| known.endpoint == endpoint)
        .is_some_and(|known| known.pinned);
    recent.retain(|known| known.endpoint != endpoint);
    recent.insert(0, RememberedEndpoint { endpoint, pinned });
    trim_recent_endpoints(recent);
}

/// Caps the list at [`MAX_RECENT_ENDPOINTS`] without letting throwaway DHCP
/// endpoints push out devices the user explicitly kept.
fn trim_recent_endpoints(recent: &mut Vec<RememberedEndpoint>) {
    while recent.len() > MAX_RECENT_ENDPOINTS {
        if let Some(index) = recent.iter().rposition(|known| !known.pinned) {
            recent.remove(index);
        } else {
            recent.pop();
        }
    }
}

fn load_ai_settings(storage: Option<&dyn eframe::Storage>) -> Option<AiSettings> {
    let serialized = storage.and_then(|storage| storage.get_string(AI_SETTINGS_STORAGE_KEY))?;
    let settings = serde_json::from_str::<AiSettings>(&serialized).ok()?;
    settings.is_usable().then_some(settings)
}

/// Undecorated windows lose the OS resize frame; re-create it with invisible
/// drag zones along the window edges (corners included).
/// Begin the OS resize drag at most once per pointer press: when the native
/// resize loop exits, winit posts a synthetic button-up that egui may see one
/// frame late, and an unconditional re-send would immediately re-enter the
/// resize loop with the button already released (the "stuck resizing" bug).
/// Self-heal a degenerate window rectangle restored from persisted state.
///
/// eframe replays the persisted window size on startup, bypassing the
/// builder's minimum size: exiting while the window was minimized once saved
/// a 157x64 rectangle that then restored on every launch, showing the app as
/// an unusable sliver. Anything below our own minimum is replaced with the
/// default; sane restored sizes (>= min) are left untouched. Minimized
/// windows report a degenerate inner rect by nature, so they are skipped.
fn heal_window_size(context: &egui::Context) {
    let info = context.input(|input| input.viewport().clone());
    if info.minimized == Some(true) {
        return;
    }
    let Some(rect) = info.inner_rect else {
        return;
    };
    let size = rect.size();
    if size.x < MIN_WINDOW_SIZE.x || size.y < MIN_WINDOW_SIZE.y {
        context.send_viewport_cmd(egui::ViewportCommand::InnerSize(DEFAULT_WINDOW_SIZE));
    }
}

fn handle_window_resize(context: &egui::Context, resize_sent: &mut bool) {
    let Some(direction) = seam_direction(context) else {
        return;
    };
    context.set_cursor_icon(seam_cursor(direction));
    let (dragging, primary_down) = context.input(|input| {
        (
            input.pointer.is_decidedly_dragging(),
            input.pointer.primary_down(),
        )
    });
    // Latch only while a gesture is actively dragging; the moment it is not
    // (button up, or pressed but not yet moved) the latch clears, so a
    // swallowed send can never poison later gestures.
    if !primary_down || !dragging {
        *resize_sent = false;
        return;
    }
    if !*resize_sent {
        *resize_sent = true;
        context.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
    }
}

/// Which resize seam the pointer currently sits in, if any.
fn seam_direction(context: &egui::Context) -> Option<egui::ResizeDirection> {
    if context.input(|input| input.viewport().maximized.unwrap_or(false)) {
        return None;
    }
    context
        .pointer_hover_pos()
        .and_then(|pos| resize_direction(pos, context.content_rect()))
}

/// One of the three window-control buttons in the title bar.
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

/// Swap the staged update over the running executable and relaunch.
///
/// Windows refuses to overwrite a running exe but happily renames it, so the
/// dance is: running → `.old`, staged `.new` → running name, spawn, exit.
/// `main` deletes the leftover `.old` on the next launch. Every failure
/// restores the previous layout so the app keeps working in place.
fn apply_pending_update() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let staged = staged_update_path(&exe);
    if !staged.exists() {
        return Err("the staged update is gone".to_owned());
    }
    let backup = exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(&exe, &backup)
        .map_err(|error| format!("cannot move the running exe aside: {error}"))?;
    if let Err(error) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::rename(&backup, &exe);
        return Err(format!("cannot put the update in place: {error}"));
    }
    match std::process::Command::new(&exe).spawn() {
        Ok(_) => std::process::exit(0),
        Err(error) => {
            // Put the old binary back; the staged one stays for another try.
            let _ = std::fs::rename(&exe, &staged);
            let _ = std::fs::rename(&backup, &exe);
            Err(format!("cannot launch the updated exe: {error}"))
        }
    }
}

/// Current Unix time in seconds, timestamping successful update checks.
fn now_epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .unwrap_or(0)
}

/// A transient confirmation chip, e.g. "Copied 192.168.1.3".
struct Toast {
    text: String,
    born: Instant,
    /// How long the chip stays up. Most confirmations are brief; a startup
    /// update hint lingers so it is not missed.
    lifetime: Duration,
}

/// Full opacity for a second, then a half-second fade, then gone.
const TOAST_LIFETIME: Duration = Duration::from_millis(1500);
/// Update hints linger longer: the check may have run before the user ever
/// opened the settings window.
const UPDATE_TOAST_LIFETIME: Duration = Duration::from_millis(4000);

/// Draw the active toast (if any) at the bottom-center of the content area
/// and expire it. An `egui::Area` on the foreground layer so panel content
/// never paints over it.
fn show_toast(ui: &mut egui::Ui, toast: &mut Option<Toast>) {
    let Some(t) = toast.as_ref() else { return };
    let age = t.born.elapsed();
    if age >= t.lifetime {
        *toast = None;
        return;
    }
    // Remaining time scaled to the half-second fade window: 1.0 while more
    // than half a second is left, then linearly down to 0.
    let alpha = ((t.lifetime - age).as_secs_f32() / 0.5).clamp(0.0, 1.0);
    let palette = theme::palette(ui.visuals().dark_mode);
    egui::Area::new(egui::Id::new("fadb-toast"))
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -28.0])
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(palette.ai_bubble.gamma_multiply(alpha))
                .stroke(Stroke::new(
                    1.0,
                    palette.bubble_stroke.gamma_multiply(alpha),
                ))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(&t.text)
                            .strong()
                            .color(ui.visuals().text_color().gamma_multiply(alpha)),
                    );
                });
        });
}

/// A top-bar button that toggles a floating window: clicking again closes
/// it, and the highlighted state mirrors whether the window is open.
fn window_toggle_button(ui: &mut egui::Ui, label: &str, open: &mut bool) {
    if ui.add(egui::Button::new(label).selected(*open)).clicked() {
        *open = !*open;
    }
}

/// The title-bar close button: neutral when idle, Windows-style red on hover.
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

/// The Fadb logo tile from `assets/` (same mark as the taskbar and exe
/// icon). Decoded once and cached as a texture on the context, so both the
/// title bar and the assistant dock share it.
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
    let img = image::load_from_memory(include_bytes!("../assets/icon-64.png"))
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

/// Invisible thickness of the window's resize seams, in points.
const RESIZE_SEAM_THICKNESS: f32 = 8.0;

/// Whether a hovered/dropped file is an APK by extension (case-insensitive —
/// Windows users often carry `.APK`).
fn is_apk_path(path: Option<&std::path::Path>) -> bool {
    path.and_then(std::path::Path::extension)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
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
fn device_state_style(language: Language, state: DeviceState) -> (&'static str, Color32) {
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

/// Which resize direction a pointer position corresponds to, when it sits in
/// an edge or corner seam of the given screen rect.
fn resize_direction(pos: egui::Pos2, screen: egui::Rect) -> Option<egui::ResizeDirection> {
    if !screen.contains(pos) {
        return None;
    }
    let near_left = pos.x - screen.left() < RESIZE_SEAM_THICKNESS;
    let near_right = screen.right() - pos.x < RESIZE_SEAM_THICKNESS;
    let near_top = pos.y - screen.top() < RESIZE_SEAM_THICKNESS;
    let near_bottom = screen.bottom() - pos.y < RESIZE_SEAM_THICKNESS;
    match (near_left, near_right, near_top, near_bottom) {
        (true, _, true, _) => Some(egui::ResizeDirection::NorthWest),
        (true, _, _, true) => Some(egui::ResizeDirection::SouthWest),
        (_, true, true, _) => Some(egui::ResizeDirection::NorthEast),
        (_, true, _, true) => Some(egui::ResizeDirection::SouthEast),
        (true, _, _, _) => Some(egui::ResizeDirection::West),
        (_, true, _, _) => Some(egui::ResizeDirection::East),
        (_, _, true, _) => Some(egui::ResizeDirection::North),
        (_, _, _, true) => Some(egui::ResizeDirection::South),
        _ => None,
    }
}

fn seam_cursor(direction: egui::ResizeDirection) -> egui::CursorIcon {
    match direction {
        egui::ResizeDirection::North => egui::CursorIcon::ResizeNorth,
        egui::ResizeDirection::South => egui::CursorIcon::ResizeSouth,
        egui::ResizeDirection::East => egui::CursorIcon::ResizeEast,
        egui::ResizeDirection::West => egui::CursorIcon::ResizeWest,
        egui::ResizeDirection::NorthEast => egui::CursorIcon::ResizeNorthEast,
        egui::ResizeDirection::NorthWest => egui::CursorIcon::ResizeNorthWest,
        egui::ResizeDirection::SouthEast => egui::CursorIcon::ResizeSouthEast,
        egui::ResizeDirection::SouthWest => egui::CursorIcon::ResizeSouthWest,
    }
}

/// The serial to auto-select for a connect the user just asked for, if the
/// fresh snapshot shows that endpoint's device online. `pending` carries the
/// adb target plus the marker's age; expired or unlisted endpoints select
/// nothing (the marker is cleared by the caller either way).
fn pending_select_target<'a>(
    pending: Option<(&str, Duration)>,
    snapshot: &'a DeviceSnapshot,
) -> Option<&'a fadb_domain::DeviceSerial> {
    let (target, age) = pending?;
    if age >= PENDING_SELECT_TTL {
        return None;
    }
    snapshot
        .devices
        .iter()
        .find(|record| {
            record.descriptor.serial.as_str() == target && record.descriptor.state.is_online()
        })
        .map(|record| &record.descriptor.serial)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_expected_panels_are_present() {
        assert_eq!(Panel::ALL.len(), 11);
        assert_eq!(Panel::ALL[0], Panel::Overview);
        assert_eq!(Panel::ALL[9], Panel::WebView);
        assert_eq!(Panel::ALL[10], Panel::Mirror);
    }

    /// One online record for `serial`, ready for snapshot construction.
    fn online_record(serial: &str) -> DeviceRecord {
        DeviceRecord {
            descriptor: fadb_domain::DeviceDescriptor {
                serial: fadb_domain::DeviceSerial::new(serial).expect("valid serial"),
                state: fadb_domain::DeviceState::Online,
                product: None,
                model: None,
                device: None,
                transport_id: None,
            },
            generation: 1,
        }
    }

    #[test]
    fn pending_select_targets_the_connected_endpoint_once_online() {
        let snapshot = DeviceSnapshot {
            devices: vec![
                online_record("emulator-5554"),
                online_record("10.240.16.196:5555"),
            ],
            selected: None,
        };
        let target = pending_select_target(
            Some(("10.240.16.196:5555", Duration::from_secs(1))),
            &snapshot,
        );
        assert_eq!(
            target.map(fadb_domain::DeviceSerial::as_str),
            Some("10.240.16.196:5555")
        );
    }

    #[test]
    fn pending_select_ignores_offline_unlisted_and_expired() {
        let mut snapshot = DeviceSnapshot {
            devices: vec![online_record("10.240.16.196:5555")],
            selected: None,
        };
        // Still authorizing: nothing to select yet.
        snapshot.devices[0].descriptor.state = fadb_domain::DeviceState::Unauthorized;
        assert_eq!(
            pending_select_target(Some(("10.240.16.196:5555", Duration::ZERO)), &snapshot),
            None
        );
        // Expired marker selects nothing even with the device online.
        snapshot.devices[0].descriptor.state = fadb_domain::DeviceState::Online;
        assert_eq!(
            pending_select_target(Some(("10.240.16.196:5555", PENDING_SELECT_TTL)), &snapshot),
            None
        );
        // No pending marker at all.
        assert_eq!(pending_select_target(None, &snapshot), None);
    }

    #[test]
    fn apk_detection_is_extension_based_and_case_insensitive() {
        assert!(is_apk_path(Some(std::path::Path::new("C:/a/b.apk"))));
        assert!(is_apk_path(Some(std::path::Path::new("app.APK"))));
        assert!(!is_apk_path(Some(std::path::Path::new("app.zip"))));
        assert!(!is_apk_path(Some(std::path::Path::new("apk"))));
        assert!(!is_apk_path(None));
    }

    #[test]
    fn initial_device_snapshot_has_no_implicit_selection() {
        assert_eq!(
            DeviceSnapshot::default().selected,
            None::<fadb_domain::DeviceSerial>
        );
    }

    #[test]
    fn resize_direction_covers_edges_and_corners() {
        use egui::ResizeDirection as Rd;
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 800.0));
        assert_eq!(
            resize_direction(egui::pos2(500.0, 400.0), screen),
            None,
            "center is not a resize seam"
        );
        assert_eq!(
            resize_direction(egui::pos2(2.0, 400.0), screen),
            Some(Rd::West)
        );
        assert_eq!(
            resize_direction(egui::pos2(998.0, 400.0), screen),
            Some(Rd::East)
        );
        assert_eq!(
            resize_direction(egui::pos2(500.0, 2.0), screen),
            Some(Rd::North)
        );
        assert_eq!(
            resize_direction(egui::pos2(500.0, 798.0), screen),
            Some(Rd::South)
        );
        assert_eq!(
            resize_direction(egui::pos2(3.0, 3.0), screen),
            Some(Rd::NorthWest)
        );
        assert_eq!(
            resize_direction(egui::pos2(997.0, 3.0), screen),
            Some(Rd::NorthEast)
        );
        assert_eq!(
            resize_direction(egui::pos2(3.0, 797.0), screen),
            Some(Rd::SouthWest)
        );
        assert_eq!(
            resize_direction(egui::pos2(997.0, 797.0), screen),
            Some(Rd::SouthEast)
        );
        assert_eq!(
            resize_direction(egui::pos2(-5.0, 400.0), screen),
            None,
            "outside the window is not a seam"
        );
    }

    fn endpoint(host: &str) -> AdbEndpoint {
        AdbEndpoint::new(host, 5555).expect("valid endpoint")
    }

    #[derive(Default)]
    struct MemoryStorage(HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn loading_storage_keeps_only_pinned_endpoints() {
        let mut storage = MemoryStorage::default();
        eframe::Storage::set_string(
            &mut storage,
            RECENT_ENDPOINTS_STORAGE_KEY,
            r#"[{"host":"10.0.0.1","port":5555,"pinned":true},
                {"host":"10.0.0.2","port":5555,"pinned":false},
                {"host":"10.0.0.3","port":5555}]"#
                .to_owned(),
        );
        let loaded = load_recent_endpoints(Some(&storage));
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].endpoint.host(), "10.0.0.1");
        assert!(loaded[0].pinned);
    }

    #[test]
    fn screenshot_directory_setting_trims_and_defaults() {
        use std::ffi::OsStr;
        let default = resolve_screenshot_directory("   ");
        assert_eq!(default.file_name(), Some(OsStr::new("screenshots")));
        assert_eq!(
            resolve_screenshot_directory(" captures/phone "),
            std::path::PathBuf::from("captures/phone")
        );
    }

    #[test]
    fn legacy_endpoint_history_parses_as_unpinned() {
        // 0.8.18 stored a bare endpoint array; those entries must read as
        // unpinned so they expire at the end of the session instead of
        // becoming permanent history.
        let legacy = r#"[{"host":"192.168.1.20","port":5555}]"#;
        let parsed: Vec<RememberedEndpoint> =
            serde_json::from_str(legacy).expect("legacy shape parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].endpoint.host(), "192.168.1.20");
        assert_eq!(parsed[0].endpoint.port(), 5555);
        assert!(!parsed[0].pinned);
    }

    #[test]
    fn pinned_endpoints_round_trip_through_storage_json() {
        let kept = vec![RememberedEndpoint {
            endpoint: endpoint("10.0.0.2"),
            pinned: true,
        }];
        let serialized = serde_json::to_string(&kept).expect("serializes");
        assert!(serialized.contains("\"pinned\":true"));
        let parsed: Vec<RememberedEndpoint> =
            serde_json::from_str(&serialized).expect("round-trips");
        assert_eq!(parsed, kept);
    }

    #[test]
    fn reconnecting_keeps_the_endpoint_pin_and_moves_it_to_the_front() {
        let pinned = endpoint("10.0.0.10");
        let other = endpoint("10.0.0.11");
        let mut recent = vec![
            RememberedEndpoint {
                endpoint: other,
                pinned: false,
            },
            RememberedEndpoint {
                endpoint: pinned.clone(),
                pinned: true,
            },
        ];
        remember_endpoint(&mut recent, pinned.clone());
        assert_eq!(recent[0].endpoint, pinned);
        assert!(recent[0].pinned, "reconnect must not clear the pin");
        assert_eq!(recent.len(), 2);
    }

    #[test]
    fn trim_evicts_unpinned_endpoints_before_pinned_ones() {
        let pinned_host = format!("10.0.0.{}", MAX_RECENT_ENDPOINTS - 1);
        let mut recent: Vec<RememberedEndpoint> = (0..MAX_RECENT_ENDPOINTS)
            .map(|index| RememberedEndpoint {
                endpoint: endpoint(&format!("10.0.0.{index}")),
                pinned: index + 1 == MAX_RECENT_ENDPOINTS,
            })
            .collect();
        remember_endpoint(&mut recent, endpoint("10.0.1.1"));
        remember_endpoint(&mut recent, endpoint("10.0.1.2"));
        assert_eq!(recent.len(), MAX_RECENT_ENDPOINTS);
        assert!(
            recent
                .iter()
                .any(|known| known.pinned && known.endpoint.host() == pinned_host),
            "the pinned endpoint survives a burst of DHCP addresses"
        );
    }
}
