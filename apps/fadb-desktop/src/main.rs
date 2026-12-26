#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod i18n;
mod panels;
mod platform;
mod quick_commands;
mod settings;
mod theme;
mod wireless;

pub use fadb::runtime;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use app::FadbApp;
use eframe::egui;
use tracing_subscriber::{EnvFilter, prelude::*};

/// Size the window opens at, also the recovery target when persisted state
/// carries a degenerate window rectangle (see `heal_window_size`).
pub const DEFAULT_WINDOW_SIZE: egui::Vec2 = egui::vec2(1180.0, 760.0);
/// Smallest window size the seam-drag resize allows.
pub const MIN_WINDOW_SIZE: egui::Vec2 = egui::vec2(900.0, 600.0);

fn main() -> eframe::Result<()> {
    // Leftover from a previous in-app update swap: the previous binary is
    // kept as `.old` only so the running exe can be renamed over; once we are
    // the fresh process it is dead weight.
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("exe.old"));
    }

    init_logging();

    let native_options = eframe::NativeOptions {
        // Undecorated: the app draws its own title bar (drag to move, window
        // controls in the top bar) and edge seams for resizing.
        viewport: egui::ViewportBuilder::default()
            .with_title("Fadb")
            .with_icon(app_icon())
            .with_decorations(false)
            .with_inner_size([DEFAULT_WINDOW_SIZE.x, DEFAULT_WINDOW_SIZE.y])
            .with_min_inner_size([MIN_WINDOW_SIZE.x, MIN_WINDOW_SIZE.y]),
        ..Default::default()
    };

    eframe::run_native(
        "Fadb",
        native_options,
        Box::new(|creation_context| Ok(Box::new(FadbApp::new(creation_context)))),
    )
}

/// Window/taskbar icon, embedded at compile time from the logo set in
/// `assets/` (taskbar, Alt+Tab; the exe file icon comes from `build.rs`).
fn app_icon() -> egui::IconData {
    let png = include_bytes!("../assets/icon-256.png");
    let img = image::load_from_memory(png)
        .expect("embedded icon is a valid PNG")
        .to_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData {
        width,
        height,
        rgba: img.into_raw(),
    }
}

/// Path of the rolling log file: `%APPDATA%\Fadb\logs\fadb.log`, or the temp
/// directory when the profile has no roaming AppData (portable/CI runs).
fn log_file_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Fadb")
        .join("logs")
        .join("fadb.log")
}

/// Installs tracing: stderr for terminal runs plus the log file. Release builds
/// are `windows_subsystem = "windows"` and own no console, so without the file
/// sink every warning about a device we do not have on the desk is lost.
fn init_logging() {
    let filter = log_filter(std::env::var("RUST_LOG").ok().as_deref());
    let console = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false);
    let file = tracing_subscriber::fmt::layer()
        .with_writer(LogFile::open(log_file_path()))
        .with_target(false)
        .with_ansi(false);
    tracing_subscriber::registry()
        .with(filter)
        .with(console)
        .with(file)
        .init();
}

/// Builds the tracing filter. An explicit, non-empty `RUST_LOG` is honoured
/// verbatim; otherwise our workspace crates log at info while third-party
/// crates stay at warn. `fadb=info` alone only matches the app's own target
/// and would drop warnings emitted from crates such as `fadb_adb` and
/// `fadb_ai`.
fn log_filter(rust_log: Option<&str>) -> EnvFilter {
    if let Some(value) = rust_log.map(str::trim).filter(|value| !value.is_empty()) {
        return EnvFilter::new(value);
    }
    ["warn", "fadb=info", "fadb_adb=info", "fadb_ai=info"]
        .into_iter()
        .fold(EnvFilter::new(""), |filter, directive| {
            filter.add_directive(directive.parse().expect("valid directive"))
        })
}

/// Largest log file kept between restarts; a normal session appends a few KiB,
/// so this is weeks of history.
const LOG_FILE_LIMIT: u64 = 4 * 1024 * 1024;

/// Append-only log sink shared by all writers. A failed open or write degrades
/// to dropping output: logging must never take the app down.
#[derive(Clone)]
struct LogFile {
    handle: Arc<Mutex<Option<std::fs::File>>>,
}

impl LogFile {
    fn open(path: PathBuf) -> Self {
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() > LOG_FILE_LIMIT) {
            // Keep exactly one previous run's worth of history.
            let _ = std::fs::rename(&path, path.with_extension("log.old"));
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok();
        Self {
            handle: Arc::new(Mutex::new(file)),
        }
    }
}

impl std::io::Write for LogFile {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let Ok(mut handle) = self.handle.lock() else {
            return Ok(buffer.len());
        };
        match handle.as_mut() {
            Some(file) => file.write(buffer),
            None => Ok(buffer.len()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let Ok(mut handle) = self.handle.lock() else {
            return Ok(());
        };
        if let Some(file) = handle.as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}

impl<'writer> tracing_subscriber::fmt::MakeWriter<'writer> for LogFile {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

#[cfg(test)]
mod log_filter_tests {
    use super::log_filter;

    #[test]
    fn default_filter_enables_workspace_crates_not_just_the_app_target() {
        let default = log_filter(None).to_string();
        assert!(default.contains("fadb=info"), "{default}");
        assert!(default.contains("fadb_adb=info"), "{default}");
        assert!(default.contains("fadb_ai=info"), "{default}");
        assert!(default.contains("warn"), "{default}");
        // A blank variable is the same as unset.
        assert_eq!(log_filter(Some("   ")).to_string(), default);
    }

    #[test]
    fn explicit_rust_log_is_used_without_extra_directives() {
        let explicit = log_filter(Some("fadb_adb=debug")).to_string();
        assert!(explicit.contains("fadb_adb=debug"), "{explicit}");
        assert!(!explicit.contains("fadb=info"), "{explicit}");
        assert!(!explicit.contains("fadb_ai=info"), "{explicit}");
    }
}
