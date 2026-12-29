use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Stroke};
use fadb_domain::{
    AdbEndpoint, BackendCommand, BridgeError, DeviceOverview, DeviceRecord, DeviceSnapshot,
    DeviceTarget,
};

use crate::{
    DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE,
    i18n::{Language, adb_download_url, error_hint, error_title, text},
    panels::{
        applications, assistant, files, layout, logcat, mirror, overview, performance, processes,
        screenshot, shell, webview,
    },
    platform,
    quick_commands::QuickCommand,
    runtime::{MirrorFrameBuffer, RuntimeBridge},
    settings::{self, SettingsAction, SettingsPanelState, SettingsView},
    theme, wireless,
};

mod ai;
mod chrome;
mod device_manager;
mod events;
mod storage;
mod update;

pub(crate) use chrome::logo;
use device_manager::device_state_style;
use storage::{
    AI_SETTINGS_STORAGE_KEY, FILE_SIZE_UNIT_STORAGE_KEY, LANGUAGE_STORAGE_KEY,
    NAVIGATION_COLLAPSED_STORAGE_KEY, QUICK_COMMANDS_STORAGE_KEY, RECENT_ENDPOINTS_STORAGE_KEY,
    RememberedEndpoint, SCREENSHOT_AUTO_CAPTURE_STORAGE_KEY,
    SCREENSHOT_CONTINUOUS_COUNT_STORAGE_KEY, SCREENSHOT_CONTINUOUS_INTERVAL_STORAGE_KEY,
    SCREENSHOT_DIRECTORY_STORAGE_KEY, TERMINAL_AUTO_CONNECT_STORAGE_KEY, THEME_STORAGE_KEY,
    language_from_storage, language_storage_code, load_ai_settings, load_quick_commands,
    load_recent_endpoints, remember_endpoint,
};
use update::UpdateState;
pub(crate) use update::UpdateStatus;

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
    settings: bool,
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
    /// Whether opening the screenshots panel captures the screen right away
    /// (persisted, default on).
    screenshot_auto_capture: bool,
    /// Number of shots in one continuous-capture run (persisted, default 10).
    screenshot_continuous_count: u32,
    /// Seconds between two shots of a continuous-capture run (persisted,
    /// default 2).
    screenshot_continuous_interval_seconds: u64,
    /// The main panel painted on the previous frame, used to detect entering
    /// the screenshots panel (the settings workspace is not a panel).
    last_shown_panel: Option<Panel>,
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
    /// UI state of the settings workspace (selected category, unapplied
    /// screenshot-folder draft, pending restore-defaults confirmation).
    settings: SettingsPanelState,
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
        let dark_mode = creation_context
            .storage
            .and_then(|storage| storage.get_string(THEME_STORAGE_KEY))
            .is_none_or(|stored| stored == "dark");
        let language = creation_context
            .storage
            .and_then(|storage| storage.get_string(LANGUAGE_STORAGE_KEY))
            .map_or(Language::Chinese, |stored| language_from_storage(&stored));
        theme::configure(&creation_context.egui_ctx, dark_mode);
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
            // Absent key means the default: capture on open.
            screenshot_auto_capture: creation_context
                .storage
                .and_then(|storage| storage.get_string(SCREENSHOT_AUTO_CAPTURE_STORAGE_KEY))
                .is_none_or(|stored| stored != "0"),
            screenshot_continuous_count: screenshot::stored_continuous_count(
                creation_context
                    .storage
                    .and_then(|storage| storage.get_string(SCREENSHOT_CONTINUOUS_COUNT_STORAGE_KEY))
                    .as_deref(),
            ),
            screenshot_continuous_interval_seconds: screenshot::stored_interval_seconds(
                creation_context
                    .storage
                    .and_then(|storage| {
                        storage.get_string(SCREENSHOT_CONTINUOUS_INTERVAL_STORAGE_KEY)
                    })
                    .as_deref(),
            ),
            last_shown_panel: None,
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
            language,
            dark_mode,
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
            settings: SettingsPanelState::default(),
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
        // Dev hook for screenshots: open the settings workspace at start.
        if std::env::var_os("FADB_SETTINGS").is_some() {
            app.windows.settings = true;
            if let Ok(category) = std::env::var("FADB_SETTINGS_TAB") {
                app.settings.open_category(&category);
            }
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
        // Dev hook for screenshots: show the "update available" indicator on
        // the settings gear without reaching the network.
        if std::env::var_os("FADB_UPDATE_BADGE").is_some() {
            app.update_state.status = UpdateStatus::Available(fadb_domain::UpdateInfo {
                version: "9.9.9".to_owned(),
                url: String::new(),
                asset_url: None,
                asset_size: None,
                checksum_url: None,
                mirrors: Vec::new(),
            });
        }
        app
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
        settings::resolve_screenshot_directory(&self.screenshot_directory)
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

    /// Shows the settings workspace in place of the main sidebar/content while
    /// `windows.settings` is set, then applies any actions it requested.
    fn settings_workspace(&mut self, context: &egui::Context) {
        let mut view = SettingsView {
            language: &mut self.language,
            dark_mode: &mut self.dark_mode,
            terminal_auto_connect: &mut self.terminal_auto_connect,
            file_size_unit: &mut self.file_size_unit,
            screenshot_directory: &mut self.screenshot_directory,
            screenshot_auto_capture: &mut self.screenshot_auto_capture,
            screenshot_continuous_count: &mut self.screenshot_continuous_count,
            screenshot_continuous_interval_seconds: &mut self
                .screenshot_continuous_interval_seconds,
            adb_path: self.adb_path.as_deref(),
            diagnostics_open: &mut self.windows.diagnostics,
            update_status: &self.update_state.status,
            auto_check: &mut self.update_state.auto_check,
            ai_form: &mut self.ai_form,
            quick_commands: &mut self.shell.quick_commands,
        };
        let actions = settings::show(context, &mut self.settings, &mut view);
        for action in actions {
            self.apply_settings_action(action, context);
        }
    }

    /// Applies a settings-workspace action after the frame is laid out.
    fn apply_settings_action(&mut self, action: SettingsAction, context: &egui::Context) {
        match action {
            SettingsAction::Close => self.windows.settings = false,
            SettingsAction::CheckForUpdates => self.check_for_updates_now(),
            SettingsAction::DownloadUpdate(info) => self.start_update_download(info),
            SettingsAction::CancelUpdateDownload(info) => self.cancel_update_download(info),
            SettingsAction::RestartToUpdate => self.restart_to_update(context),
            SettingsAction::ConfigureAi(settings) => {
                self.send(BackendCommand::ConfigureAi(settings));
            }
        }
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

    fn screenshot_panel(
        &mut self,
        ui: &mut egui::Ui,
        selected: Option<&DeviceRecord>,
        just_opened: bool,
    ) -> Vec<BackendCommand> {
        let directory = self.resolved_screenshot_directory();
        let mut commands = Vec::new();
        if just_opened
            && let Some(command) = self
                .screenshot
                .capture_on_open(selected, self.screenshot_auto_capture)
        {
            commands.push(command);
        }
        commands.extend(screenshot::show(
            ui,
            self.language,
            selected,
            &mut self.screenshot,
            &directory,
            screenshot::ContinuousCaptureOptions {
                count: self.screenshot_continuous_count,
                interval_seconds: self.screenshot_continuous_interval_seconds,
            },
        ));
        commands
    }

    fn central_panel(&mut self, context: &egui::Context) {
        self.refresh_live_panels(context);
        let just_opened = self.last_shown_panel != Some(self.active_panel);
        self.last_shown_panel = Some(self.active_panel);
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
                    Panel::Screenshot => self.screenshot_panel(ui, selected.as_ref(), just_opened),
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
        events::process_events(self);
        let selected_for_capture = self.selected_record().cloned();
        if let Some(command) = self
            .screenshot
            .tick(selected_for_capture.as_ref(), Instant::now())
        {
            self.send(command);
        }
        if let Some(delay) = self.screenshot.next_repaint_delay(Instant::now()) {
            context.request_repaint_after(delay);
        }
        self.maybe_auto_check_update(context);
        self.handle_apk_drop(context);
        if let Some(command) = self
            .files
            .reconcile_target(self.selected_record().map(DeviceRecord::target))
        {
            self.send(command);
        }
        if self.assistant.open_settings {
            self.assistant.open_settings = false;
            self.windows.settings = true;
            self.settings.open_category("ai");
        }
        handle_window_resize(context, &mut self.resize_sent);
        chrome::top_bar(self, context);
        if self.windows.settings {
            self.settings_workspace(context);
        } else {
            chrome::side_bar(self, context);
            if self.assistant_open {
                self.assistant_dock(context);
            }
            self.central_panel(context);
        }
        if self.windows.devices {
            for command in wireless::auto(&mut self.wireless) {
                self.send(command);
            }
            device_manager::show(self, context);
        }
        if self.windows.diagnostics {
            self.diagnostics(context);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.runtime.shutdown();
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(
            THEME_STORAGE_KEY,
            if self.dark_mode { "dark" } else { "light" }.to_owned(),
        );
        storage.set_string(
            LANGUAGE_STORAGE_KEY,
            language_storage_code(self.language).to_owned(),
        );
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
        storage.set_string(
            SCREENSHOT_AUTO_CAPTURE_STORAGE_KEY,
            if self.screenshot_auto_capture {
                "1".to_owned()
            } else {
                "0".to_owned()
            },
        );
        storage.set_string(
            SCREENSHOT_CONTINUOUS_COUNT_STORAGE_KEY,
            self.screenshot_continuous_count.to_string(),
        );
        storage.set_string(
            SCREENSHOT_CONTINUOUS_INTERVAL_STORAGE_KEY,
            self.screenshot_continuous_interval_seconds.to_string(),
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
        self.save_update_prefs(storage);
    }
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

/// Swap the staged update over the running executable and relaunch.
///
/// Windows refuses to overwrite a running exe but happily renames it, so the
/// dance is: running → `.old`, staged `.new` → running name, spawn, exit.
/// `main` deletes the leftover `.old` on the next launch. Every failure
/// restores the previous layout so the app keeps working in place.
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

/// Invisible thickness of the window's resize seams, in points.
const RESIZE_SEAM_THICKNESS: f32 = 8.0;

/// Whether a hovered/dropped file is an APK by extension (case-insensitive —
/// Windows users often carry `.APK`).
fn is_apk_path(path: Option<&std::path::Path>) -> bool {
    path.and_then(std::path::Path::extension)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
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

    #[test]
    fn screenshot_directory_setting_trims_and_defaults() {
        use std::ffi::OsStr;
        let default = settings::resolve_screenshot_directory("   ");
        assert_eq!(default.file_name(), Some(OsStr::new("screenshots")));
        assert_eq!(
            settings::resolve_screenshot_directory(" captures/phone "),
            std::path::PathBuf::from("captures/phone")
        );
    }
}
