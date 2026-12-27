use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use eframe::egui::{self, Color32};
use fadb_domain::{
    BackendCommand, BackendEvent, BridgeError, DeviceRecord, DeviceTarget, ErrorCode, OperationId,
    ScreenshotData, ScreenshotFormat,
};

use crate::{
    i18n::{Language, error_text, text},
    platform,
};

/// A continuous-capture burst may take at most this many screenshots without
/// any extra confirmation. A larger count needs the explicit second step in
/// the settings page.
pub const CONTINUOUS_COUNT_LIMIT: u32 = 100;
/// Hard ceiling for a single burst even after the explicit confirmation.
pub const CONTINUOUS_COUNT_MAX: u32 = 1_000;
/// Number of screenshots in a burst when the user has not configured one.
pub const CONTINUOUS_DEFAULT_COUNT: u32 = 10;
/// Pause between two burst screenshots when the user has not configured one.
pub const CONTINUOUS_DEFAULT_INTERVAL_SECONDS: u64 = 2;
/// Largest pause between two burst screenshots (one hour).
pub const CONTINUOUS_MAX_INTERVAL_SECONDS: u64 = 3_600;
/// A burst stops before taking the next screenshot when the target volume has
/// less free space than this left.
pub const MIN_FREE_DISK_SPACE: u64 = 512 * 1024 * 1024;

static SCREENSHOT_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// User-configured shape of a continuous-capture burst.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContinuousCaptureOptions {
    pub count: u32,
    pub interval_seconds: u64,
}

/// Number of screenshots persisted in the last burst, falling back to the
/// default when the stored value is missing or out of range.
#[must_use]
pub fn stored_continuous_count(stored: Option<&str>) -> u32 {
    stored
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|count| (1..=CONTINUOUS_COUNT_MAX).contains(count))
        .unwrap_or(CONTINUOUS_DEFAULT_COUNT)
}

/// Pause between burst screenshots (seconds) from persisted storage, falling
/// back to the default when missing or out of range.
#[must_use]
pub fn stored_interval_seconds(stored: Option<&str>) -> u64 {
    stored
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|seconds| (1..=CONTINUOUS_MAX_INTERVAL_SECONDS).contains(seconds))
        .unwrap_or(CONTINUOUS_DEFAULT_INTERVAL_SECONDS)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DisplayMode {
    Fit,
    Actual,
}

/// Why a continuous-capture burst ended, shown as a small status line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ContinuousNotice {
    Completed { saved: u32, total: u32 },
    Stopped { saved: u32, total: u32 },
    DeviceLost { saved: u32, total: u32 },
    LowDisk { saved: u32, total: u32 },
}

impl ContinuousNotice {
    fn key(self) -> &'static str {
        match self {
            Self::Completed { .. } => "screenshot_continuous_completed",
            Self::Stopped { .. } => "screenshot_continuous_stopped",
            Self::DeviceLost { .. } => "screenshot_continuous_device_lost",
            Self::LowDisk { .. } => "screenshot_continuous_low_disk",
        }
    }

    fn progress(self) -> (u32, u32) {
        match self {
            Self::Completed { saved, total }
            | Self::Stopped { saved, total }
            | Self::DeviceLost { saved, total }
            | Self::LowDisk { saved, total } => (saved, total),
        }
    }
}

/// A running burst. The output directory and snapshot are captured when the
/// burst starts so later selection changes never redirect the files; the
/// panel's own target reconciliation stops the burst when the target changes.
struct ContinuousRun {
    directory: PathBuf,
    total: u32,
    saved: u32,
    interval: Duration,
    /// When the next capture may be requested; `None` while one is in flight.
    next_capture_at: Option<Instant>,
    in_flight: bool,
}

pub struct ScreenshotPanelState {
    target: Option<DeviceTarget>,
    request_id: Option<OperationId>,
    loading: bool,
    error: Option<BridgeError>,
    texture: Option<egui::TextureHandle>,
    color_image: Option<egui::ColorImage>,
    raw_png: Option<Vec<u8>>,
    dimensions: Option<[usize; 2]>,
    display_mode: DisplayMode,
    saved_path: Option<PathBuf>,
    continuous: Option<ContinuousRun>,
    continuous_notice: Option<ContinuousNotice>,
}

impl Default for ScreenshotPanelState {
    fn default() -> Self {
        Self {
            target: None,
            request_id: None,
            loading: false,
            error: None,
            texture: None,
            color_image: None,
            raw_png: None,
            dimensions: None,
            display_mode: DisplayMode::Fit,
            saved_path: None,
            continuous: None,
            continuous_notice: None,
        }
    }
}

impl ScreenshotPanelState {
    pub fn reconcile_target(&mut self, selected: Option<&DeviceRecord>) {
        let target = selected.map(DeviceRecord::target);
        if self.target != target {
            self.target = target;
            self.request_id = None;
            self.loading = false;
            self.error = None;
            self.texture = None;
            self.color_image = None;
            self.raw_png = None;
            self.dimensions = None;
            self.saved_path = None;
            if let Some(run) = self.continuous.take() {
                self.continuous_notice = Some(ContinuousNotice::DeviceLost {
                    saved: run.saved,
                    total: run.total,
                });
            }
        }
    }

    fn matches(&self, target: &DeviceTarget, request_id: OperationId) -> bool {
        self.target.as_ref() == Some(target) && self.request_id == Some(request_id)
    }

    pub fn handle_event(&mut self, context: &egui::Context, event: &BackendEvent) {
        match event {
            BackendEvent::ScreenshotLoading {
                target, request_id, ..
            } if self.matches(target, *request_id) => {
                self.loading = true;
                self.error = None;
            }
            BackendEvent::ScreenshotCaptured {
                target,
                request_id,
                data,
            } if self.matches(target, *request_id) => {
                self.loading = false;
                self.error = None;
                self.apply_screenshot_data(context, data);
                self.finish_continuous_capture();
            }
            BackendEvent::ScreenshotFailed {
                target,
                request_id,
                error,
            } if self.matches(target, *request_id) => {
                self.loading = false;
                self.error = Some(error.clone());
                if let Some(run) = self.continuous.take() {
                    self.request_id = None;
                    self.continuous_notice = Some(ContinuousNotice::Stopped {
                        saved: run.saved,
                        total: run.total,
                    });
                }
            }
            _ => {}
        }
    }

    fn apply_screenshot_data(&mut self, context: &egui::Context, data: &ScreenshotData) {
        let decoded = match data {
            ScreenshotData::DecodedRgba8(image) | ScreenshotData::DecodedWithPng { image, .. } => {
                Some(image)
            }
            ScreenshotData::RawPng(_) => None,
        };
        if let Some(image) = decoded {
            let size = [
                usize::try_from(image.width()).unwrap_or_default(),
                usize::try_from(image.height()).unwrap_or_default(),
            ];
            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, image.rgba());
            if let Some(texture) = self.texture.as_mut() {
                texture.set(color_image.clone(), egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(context.load_texture(
                    "fadb-device-screenshot",
                    color_image.clone(),
                    egui::TextureOptions::LINEAR,
                ));
            }
            self.color_image = Some(color_image);
            self.dimensions = Some(size);
        }
        match data {
            ScreenshotData::RawPng(png) | ScreenshotData::DecodedWithPng { png, .. } => {
                self.raw_png = Some(png.as_bytes().to_vec());
            }
            ScreenshotData::DecodedRgba8(_) => {}
        }
    }

    fn capture(&mut self) -> Option<BackendCommand> {
        let target = self.target.clone()?;
        let request_id = OperationId::new();
        self.request_id = Some(request_id);
        self.loading = true;
        self.error = None;
        self.continuous_notice = None;
        Some(BackendCommand::CaptureScreenshot {
            target,
            request_id,
            format: ScreenshotFormat::RawPng,
        })
    }

    /// Starts a single screenshot when the screenshot panel is entered, if the
    /// setting is enabled and the selected device is online.
    pub fn capture_on_open(
        &mut self,
        selected: Option<&DeviceRecord>,
        enabled: bool,
    ) -> Option<BackendCommand> {
        self.reconcile_target(selected);
        if !enabled || self.loading || self.continuous.is_some() {
            return None;
        }
        let record = selected?;
        if !record.descriptor.state.is_online() {
            return None;
        }
        self.error = None;
        self.capture()
    }

    /// Starts a continuous-capture burst. The first screenshot is requested
    /// immediately; the rest follow at the configured interval until the
    /// requested count is saved or one of the safety stops triggers.
    pub fn start_continuous(
        &mut self,
        selected: Option<&DeviceRecord>,
        directory: &Path,
        options: ContinuousCaptureOptions,
    ) -> Option<BackendCommand> {
        self.reconcile_target(selected);
        if self.loading || self.continuous.is_some() {
            return None;
        }
        let record = selected?;
        if !record.descriptor.state.is_online() {
            return None;
        }
        let count = options.count.clamp(1, CONTINUOUS_COUNT_MAX);
        let interval_seconds = options
            .interval_seconds
            .clamp(1, CONTINUOUS_MAX_INTERVAL_SECONDS);
        if let Err(error) = fs::create_dir_all(directory) {
            self.error = Some(save_error(&error));
            return None;
        }
        if let Some(free) = platform::available_disk_space(directory)
            && free < MIN_FREE_DISK_SPACE
        {
            self.error = Some(low_disk_error(free));
            return None;
        }
        let command = self.capture()?;
        let request_id = self.request_id;
        self.continuous = Some(ContinuousRun {
            directory: directory.to_path_buf(),
            total: count,
            saved: 0,
            interval: Duration::from_secs(interval_seconds),
            next_capture_at: None,
            in_flight: request_id.is_some(),
        });
        Some(command)
    }

    /// Stops an active burst. An in-flight capture is detached: its late
    /// result no longer matches a request id and is ignored.
    pub fn stop_continuous(&mut self) {
        if let Some(run) = self.continuous.take() {
            self.request_id = None;
            self.loading = false;
            self.continuous_notice = Some(ContinuousNotice::Stopped {
                saved: run.saved,
                total: run.total,
            });
        }
    }

    /// After the active burst screenshot arrived: save it into the burst's
    /// directory and schedule the next one, or finish the burst.
    fn finish_continuous_capture(&mut self) {
        let Some(run) = self.continuous.as_ref() else {
            return;
        };
        if !run.in_flight {
            return;
        }
        let directory = run.directory.clone();
        let saved_bytes = self.raw_png.clone();
        let Some(bytes) = saved_bytes else {
            if let Some(run) = self.continuous.take() {
                self.error = Some(BridgeError::new(
                    ErrorCode::Internal,
                    "screenshot.save_failed",
                    "the device returned an image without PNG data",
                ));
                self.continuous_notice = Some(ContinuousNotice::Stopped {
                    saved: run.saved,
                    total: run.total,
                });
            }
            return;
        };
        match write_png(&directory, &bytes) {
            Ok(path) => {
                self.saved_path = Some(path);
                let (saved, total, complete) = {
                    let run = self
                        .continuous
                        .as_mut()
                        .expect("the burst was checked to be active");
                    run.saved += 1;
                    run.in_flight = false;
                    (run.saved, run.total, run.saved >= run.total)
                };
                if complete {
                    self.continuous = None;
                    self.continuous_notice = Some(ContinuousNotice::Completed { saved, total });
                } else if let Some(run) = self.continuous.as_mut() {
                    run.next_capture_at = Some(Instant::now() + run.interval);
                }
            }
            Err(error) => {
                self.error = Some(save_error(&error));
                if let Some(run) = self.continuous.take() {
                    self.continuous_notice = Some(ContinuousNotice::Stopped {
                        saved: run.saved,
                        total: run.total,
                    });
                }
            }
        }
    }

    /// Advances time-driven screenshot work once per UI frame. Returns a
    /// capture command when the next burst screenshot is due and the disk
    /// still has enough free space.
    pub fn tick(
        &mut self,
        selected: Option<&DeviceRecord>,
        now: Instant,
    ) -> Option<BackendCommand> {
        self.reconcile_target(selected);
        let online = selected.is_some_and(|record| record.descriptor.state.is_online());
        let run = self.continuous.as_ref()?;
        if !online {
            let run = self.continuous.take().expect("burst was just observed");
            self.request_id = None;
            self.loading = false;
            self.continuous_notice = Some(ContinuousNotice::DeviceLost {
                saved: run.saved,
                total: run.total,
            });
            return None;
        }
        if run.in_flight {
            return None;
        }
        let due = run.next_capture_at?;
        if now < due {
            return None;
        }
        let directory = run.directory.clone();
        if let Some(free) = platform::available_disk_space(&directory)
            && free < MIN_FREE_DISK_SPACE
        {
            let run = self.continuous.take().expect("burst was just observed");
            self.loading = false;
            self.error = Some(low_disk_error(free));
            self.continuous_notice = Some(ContinuousNotice::LowDisk {
                saved: run.saved,
                total: run.total,
            });
            return None;
        }
        {
            let run = self.continuous.as_mut()?;
            run.in_flight = true;
            run.next_capture_at = None;
        }
        let command = self.capture();
        if command.is_none()
            && let Some(run) = self.continuous.take()
        {
            self.loading = false;
            self.continuous_notice = Some(ContinuousNotice::Stopped {
                saved: run.saved,
                total: run.total,
            });
        }
        command
    }

    /// How long until the next burst screenshot is due, or `None` when the
    /// burst is waiting for a result or nothing is running.
    pub fn next_repaint_delay(&self, now: Instant) -> Option<Duration> {
        let run = self.continuous.as_ref()?;
        let due = run.next_capture_at?;
        Some(due.saturating_duration_since(now))
    }

    fn save_png(&mut self, directory: &Path) -> Result<PathBuf, std::io::Error> {
        let bytes = self.raw_png.as_deref().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "raw PNG is not available")
        })?;
        let path = write_png(directory, bytes)?;
        self.saved_path = Some(path.clone());
        Ok(path)
    }
}

fn save_error(error: &std::io::Error) -> BridgeError {
    BridgeError::new(
        ErrorCode::Internal,
        "screenshot.save_failed",
        error.to_string(),
    )
}

fn low_disk_error(free_bytes: u64) -> BridgeError {
    BridgeError::new(
        ErrorCode::Internal,
        "screenshot.low_disk_space",
        format!(
            "only {} MiB free; at least {} MiB are required",
            free_bytes / (1024 * 1024),
            MIN_FREE_DISK_SPACE / (1024 * 1024)
        ),
    )
}

/// Writes `bytes` into a new, never-overwritten PNG file inside `directory`.
/// The name combines a millisecond timestamp and a process-wide sequence so
/// bursts and manual saves within the same second cannot collide.
fn write_png(directory: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    for _ in 0..8 {
        let sequence = SCREENSHOT_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!("fadb-{millis}-{sequence}.png"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique screenshot file name",
    ))
}

/// Opens (creating it first when needed) the screenshot output directory in
/// the platform file manager. Failures surface in the panel / error card.
pub fn open_directory(directory: &Path) -> std::io::Result<()> {
    fs::create_dir_all(directory)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(directory)
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(directory).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(directory)
            .spawn()?;
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
pub fn show(
    ui: &mut egui::Ui,
    language: Language,
    selected: Option<&DeviceRecord>,
    state: &mut ScreenshotPanelState,
    directory: &Path,
    options: ContinuousCaptureOptions,
) -> Vec<BackendCommand> {
    state.reconcile_target(selected);
    let mut commands = Vec::new();
    let online = selected.is_some_and(|record| record.descriptor.state.is_online());
    let continuous_active = state.continuous.is_some();
    ui.horizontal_wrapped(|ui| {
        let label = if state.texture.is_some() {
            text(language, "screenshot_retake")
        } else {
            text(language, "screenshot_capture")
        };
        if ui
            .add_enabled(
                online && !state.loading && !continuous_active,
                egui::Button::new(label),
            )
            .clicked()
            && let Some(command) = state.capture()
        {
            commands.push(command);
        }
        if continuous_active {
            if ui
                .button(text(language, "screenshot_continuous_stop"))
                .clicked()
            {
                state.stop_continuous();
            }
        } else if ui
            .add_enabled(
                online && !state.loading,
                egui::Button::new(text(language, "screenshot_continuous_start")),
            )
            .on_hover_text(format!(
                "{} {}-{} s",
                text(language, "screenshot_continuous_start_hint"),
                options.count,
                options.interval_seconds
            ))
            .clicked()
            && let Some(command) = state.start_continuous(selected, directory, options)
        {
            commands.push(command);
        }
        if ui
            .add_enabled(
                state.raw_png.is_some() && !continuous_active,
                egui::Button::new(text(language, "screenshot_save_png")),
            )
            .clicked()
            && let Err(error) = state.save_png(directory)
        {
            state.error = Some(save_error(&error));
        }
        if ui
            .button(text(language, "screenshot_open_directory"))
            .clicked()
            && let Err(error) = open_directory(directory)
        {
            state.error = Some(BridgeError::new(
                ErrorCode::Internal,
                "screenshot.open_directory_failed",
                error.to_string(),
            ));
        }
        ui.selectable_value(
            &mut state.display_mode,
            DisplayMode::Fit,
            text(language, "screenshot_fit"),
        );
        ui.selectable_value(
            &mut state.display_mode,
            DisplayMode::Actual,
            text(language, "screenshot_actual"),
        );
        if ui
            .add_enabled(
                state.color_image.is_some(),
                egui::Button::new(text(language, "screenshot_copy_image")),
            )
            .clicked()
            && let Some(image) = state.color_image.clone()
        {
            ui.ctx().copy_image(image);
        }
    });

    if let Some(run) = &state.continuous {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!(
                "{} {}/{}",
                text(language, "screenshot_continuous_progress"),
                run.saved,
                run.total
            ));
        });
    } else if let Some(notice) = state.continuous_notice {
        let (saved, total) = notice.progress();
        ui.label(
            egui::RichText::new(format!("{} {saved}/{total}", text(language, notice.key())))
                .small()
                .weak(),
        );
    }
    if state.loading && state.continuous.is_none() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text(language, "screenshot_capturing"));
        });
    }
    if let Some(error) = &state.error {
        ui.colored_label(Color32::LIGHT_RED, error_text(language, error));
    }
    if let Some(path) = &state.saved_path {
        ui.small(format!(
            "{}{}",
            text(language, "screenshot_saved"),
            path.display()
        ));
    }
    if let Some([width, height]) = state.dimensions {
        ui.small(format!(
            "{width} × {height} {}",
            text(language, "screenshot_pixels")
        ));
    }

    let Some(texture) = &state.texture else {
        ui.vertical_centered(|ui| {
            ui.add_space(90.0);
            ui.label(text(language, "screenshot_hint"));
        });
        return commands;
    };

    egui::ScrollArea::both()
        .id_salt("screenshot-view")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let natural = texture.size_vec2();
            let size = match state.display_mode {
                DisplayMode::Actual => natural,
                DisplayMode::Fit => {
                    let available = ui.available_size();
                    let scale = (available.x / natural.x)
                        .min(available.y / natural.y)
                        .clamp(0.01, 1.0);
                    natural * scale
                }
            };
            ui.add(
                egui::Image::from_texture(texture)
                    .fit_to_exact_size(size)
                    .maintain_aspect_ratio(true),
            );
        });
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use fadb_domain::{DeviceDescriptor, DeviceSerial, DeviceState, RawScreenshotPng};

    fn record(state: DeviceState, generation: u64) -> DeviceRecord {
        DeviceRecord {
            descriptor: DeviceDescriptor {
                serial: DeviceSerial::new("TEST-SERIAL").expect("valid serial"),
                state,
                product: None,
                model: None,
                device: None,
                transport_id: None,
            },
            generation,
        }
    }

    fn temp_directory(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fadb-screenshot-{name}-{}", uuid::Uuid::new_v4()))
    }

    fn raw_png_event(record: &DeviceRecord, request_id: OperationId, bytes: &[u8]) -> BackendEvent {
        BackendEvent::ScreenshotCaptured {
            target: record.target(),
            request_id,
            data: ScreenshotData::RawPng(RawScreenshotPng::new(bytes.to_vec())),
        }
    }

    fn requested_id(command: BackendCommand) -> OperationId {
        match command {
            BackendCommand::CaptureScreenshot { request_id, .. } => request_id,
            other => panic!("expected a screenshot command, got {other:?}"),
        }
    }

    #[test]
    fn fresh_state_has_no_capture_target() {
        let state = ScreenshotPanelState::default();
        assert!(state.target.is_none());
        assert!(!state.loading);
    }

    #[test]
    fn capture_on_open_requires_enabled_setting_and_an_online_device() {
        let online = record(DeviceState::Online, 1);
        let offline = record(DeviceState::Offline, 1);
        let mut state = ScreenshotPanelState::default();
        assert!(state.capture_on_open(Some(&online), false).is_none());
        assert!(state.capture_on_open(Some(&offline), true).is_none());
        assert!(state.capture_on_open(None, true).is_none());
        assert!(state.capture_on_open(Some(&online), true).is_some());
        assert!(state.loading);
        // Repeated calls while a capture is in flight must not start another.
        assert!(state.capture_on_open(Some(&online), true).is_none());
    }

    #[test]
    fn continuous_capture_saves_each_shot_and_stops_at_the_total() {
        let directory = temp_directory("burst");
        let device = record(DeviceState::Online, 1);
        let mut state = ScreenshotPanelState::default();
        let command = state
            .start_continuous(
                Some(&device),
                &directory,
                ContinuousCaptureOptions {
                    count: 2,
                    interval_seconds: 1,
                },
            )
            .expect("burst starts with a capture");
        let context = egui::Context::default();
        state.handle_event(
            &context,
            &raw_png_event(&device, requested_id(command), b"first"),
        );
        let run = state.continuous.as_ref().expect("burst continues");
        assert_eq!((run.saved, run.total, run.in_flight), (1, 2, false));
        let now = Instant::now();
        assert!(state.next_repaint_delay(now).is_some());
        assert!(
            state.tick(Some(&device), now).is_none(),
            "the next shot waits for the interval"
        );
        let due = state
            .continuous
            .as_ref()
            .and_then(|run| run.next_capture_at)
            .expect("a due time is scheduled");
        let second = state
            .tick(Some(&device), due)
            .expect("due burst takes the next screenshot");
        state.handle_event(
            &context,
            &raw_png_event(&device, requested_id(second), b"second"),
        );
        assert!(state.continuous.is_none());
        assert_eq!(
            state.continuous_notice,
            Some(ContinuousNotice::Completed { saved: 2, total: 2 })
        );
        assert!(state.next_repaint_delay(Instant::now()).is_none());
        let mut names: Vec<_> = fs::read_dir(&directory)
            .expect("burst directory is readable")
            .map(|entry| entry.expect("entry is readable").file_name())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "both screenshots are saved");
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_burst_stops_when_the_device_changes_or_capture_fails() {
        let directory = temp_directory("lost");
        let device = record(DeviceState::Online, 1);
        let mut state = ScreenshotPanelState::default();
        state
            .start_continuous(
                Some(&device),
                &directory,
                ContinuousCaptureOptions {
                    count: 5,
                    interval_seconds: 60,
                },
            )
            .expect("burst starts");
        assert!(
            state.tick(Some(&device), Instant::now()).is_none(),
            "still in flight"
        );
        let other = record(DeviceState::Online, 2);
        assert!(state.tick(Some(&other), Instant::now()).is_none());
        assert!(state.continuous.is_none());
        assert_eq!(
            state.continuous_notice,
            Some(ContinuousNotice::DeviceLost { saved: 0, total: 5 })
        );

        let mut state = ScreenshotPanelState::default();
        let command = state
            .start_continuous(
                Some(&device),
                &directory,
                ContinuousCaptureOptions {
                    count: 5,
                    interval_seconds: 1,
                },
            )
            .expect("burst starts");
        let error = BridgeError::new(ErrorCode::AdbFailed, "screenshot.capture_failed", "failed");
        state.handle_event(
            &egui::Context::default(),
            &BackendEvent::ScreenshotFailed {
                target: device.target(),
                request_id: requested_id(command),
                error: error.clone(),
            },
        );
        assert!(state.continuous.is_none());
        assert_eq!(
            state.continuous_notice,
            Some(ContinuousNotice::Stopped { saved: 0, total: 5 })
        );
        assert_eq!(state.error.as_ref(), Some(&error));
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn manual_stop_detaches_the_in_flight_capture() {
        let directory = temp_directory("stop");
        let device = record(DeviceState::Online, 1);
        let mut state = ScreenshotPanelState::default();
        let command = state
            .start_continuous(
                Some(&device),
                &directory,
                ContinuousCaptureOptions {
                    count: 5,
                    interval_seconds: 1,
                },
            )
            .expect("burst starts");
        state.stop_continuous();
        let context = egui::Context::default();
        state.handle_event(
            &context,
            &raw_png_event(&device, requested_id(command), b"late"),
        );
        // The late result was ignored: nothing was saved and no new shot runs.
        assert!(state.raw_png.is_none());
        assert!(state.continuous.is_none());
        assert!(
            fs::read_dir(&directory)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(true)
        );
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn stored_continuous_settings_fall_back_to_defaults() {
        assert_eq!(stored_continuous_count(None), CONTINUOUS_DEFAULT_COUNT);
        assert_eq!(
            stored_continuous_count(Some("abc")),
            CONTINUOUS_DEFAULT_COUNT
        );
        assert_eq!(stored_continuous_count(Some("0")), CONTINUOUS_DEFAULT_COUNT);
        assert_eq!(
            stored_continuous_count(Some("1001")),
            CONTINUOUS_DEFAULT_COUNT
        );
        assert_eq!(stored_continuous_count(Some("1000")), 1000);
        assert_eq!(stored_continuous_count(Some(" 25 ")), 25);
        assert_eq!(
            stored_interval_seconds(None),
            CONTINUOUS_DEFAULT_INTERVAL_SECONDS
        );
        assert_eq!(
            stored_interval_seconds(Some("0")),
            CONTINUOUS_DEFAULT_INTERVAL_SECONDS
        );
        assert_eq!(
            stored_interval_seconds(Some("3601")),
            CONTINUOUS_DEFAULT_INTERVAL_SECONDS
        );
        assert_eq!(stored_interval_seconds(Some("3600")), 3600);
        assert_eq!(stored_interval_seconds(Some(" 5 ")), 5);
    }

    #[cfg(windows)]
    #[test]
    fn available_disk_space_reports_the_volume_holding_the_directory() {
        let free = platform::available_disk_space(&std::env::temp_dir());
        assert!(free.is_some_and(|bytes| bytes > 0));
    }
}
