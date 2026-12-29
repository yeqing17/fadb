<div align="center">
  <img src="docs/social-preview.png" width="640" alt="fadb — a featherweight ADB toolbox, in Rust"/>
  <p>
    <a href="CHANGELOG.md"><img alt="Version" src="https://img.shields.io/github/v/tag/yeqing17/fadb?label=version&sort=semver&color=3DDC84"></a>
    <a href="https://crates.io/crates/fadb"><img alt="crates.io" src="https://img.shields.io/crates/v/fadb?color=3DDC84"></a>
    <a href="rust-toolchain.toml"><img alt="Rust" src="https://img.shields.io/badge/rust-1.90-DEA584?logo=rust&logoColor=white"></a>
    <a href="https://github.com/emilk/egui"><img alt="GUI" src="https://img.shields.io/badge/GUI-egui%20%2F%20eframe-FEBD2F"></a>
    <img alt="Platform" src="https://img.shields.io/badge/platform-Windows-4A90D9">
    <a href="https://github.com/yeqing17/fadb/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/yeqing17/fadb/actions/workflows/ci.yml/badge.svg"></a>
    <a href="LICENSE-MIT"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue"></a>
  </p>
  <p><a href="README.md">中文</a> | <a href="README.en.md">English</a></p>
</div>

**fadb** is an independently implemented, pure-Rust desktop toolkit for inspecting and managing Android devices through ADB — lightweight, ready out of the box. Windows is the supported platform for now. See [`docs/feature-matrix.md`](docs/en/feature-matrix.md) for scope and roadmap, and [`CHANGELOG.md`](CHANGELOG.md) for the full history.

## ✨ Features

### 📱 Devices & Connection

- **Device discovery:** automatic discovery of USB and network devices, with explicit selection before any action.
- **Device manager:** wireless pairing, `adb tcpip 5555`, mDNS discovery, direct network connects with one-click disconnect. The device list refreshes every three seconds, so disconnected devices disappear. Recent endpoints last for the current session only; fixed-IP debug devices can be kept across restarts with one click.

### 🛠 Toolkit

- **Interactive shell:** binary-safe two-way streaming with mouse-wheel and draggable scrollbar scrollback plus Shift+PageUp/PageDown paging, drag-to-select text (release to copy), a right-click menu for copy/paste, and bracketed paste. The quick-command bar is customizable, persisted locally, and supports JSON import/export.
- **Files:** browse remote directories; upload/download with explicit overwrite confirmation and cancellation; create folders, rename, delete files and directories (recursive deletion is confirmed). The listing shows modification times and sorts by name/size/time.
- **Applications:** installed packages with launcher icons and version/installer/permission details; launch, force stop, clear data, freeze/unfreeze, and APK install (just drag it into the window) — destructive actions always require confirmation.

### 📊 Observability

- **Overview:** model, serial, Android/kernel version, CPU, memory, storage, battery, and resolution at a glance — click any field to copy it.
- **Processes & performance:** a process table (PID/user/CPU/memory) that refreshes automatically; CPU, memory, storage, and battery continuously sampled and charted as gradient area plots, with the sampling interval adapting to the device.
- **Logcat:** live `logcat -v threadtime` streaming with level colors, filters, pause, autoscroll, and save-to-file.
- **Layout inspector:** the foreground view hierarchy via `uiautomator dump`, rendered as a searchable tree with per-node attributes, copyable dumps, and XML export.
- **WebView inspection:** discovers WebView debug sockets on the device, forwards a port, lists debuggable pages, and opens them in Chrome DevTools.

### 🎬 Screenshot & Mirroring

- **Screenshots:** binary-safe `screencap` with off-thread PNG decoding, fit/100% modes, image copy, and PNG export; opening the panel can capture immediately (on by default, configurable in Settings), and continuous capture runs with a configurable shot count and interval (up to 100 shots directly, more requires confirmation, hard cap 1000; stops automatically on low disk space or device changes).
- **Mirroring:** forward-tunnel mirroring with the pinned scrcpy server 3.3.4, adjustable max size/bitrate, key-based remote control, and one-tap MP4 recording.

### 🤖 AI Assistant

- A docked panel for any OpenAI-compatible endpoint; base URL, API key, and model stay on your machine, and the system prompt anchors answers to Android debugging and standard `adb` commands.

## 🖥 Desktop UI

- Simplified Chinese / English switch and light / dark themes.
- The left navigation collapses to an icon rail; the choice is remembered across launches.
- The settings page (gear in the top bar) is its own workspace with a left category rail (General, Devices & ADB, Terminal, Files, Screenshots, AI, About) and independently scrolling group cards on the right. It gathers theme, language, ADB info (executable path, version, device count), terminal auto-connect and quick-command management (add, edit, reorder, delete, and JSON import/export right in settings), the file size unit, the screenshot folder and capture behaviour (capture on open, continuous shot count and interval), and about information (version, update check, in-app upgrade, plus the bundled changelog: every version starts collapsed and expands on click to show its added/changed/fixed notes), and can restore a single category's defaults. A pulsing green dot on the top-bar settings button signals that an update is available.
- Frameless custom window: drag the title bar to move, drag the edges to resize, double-click to maximize.

## 🚀 Getting started

**Install (requires Rust 1.90+; the first install compiles for a few minutes):**

```bash
cargo install fadb
```

Prefer no Rust toolchain? Grab the prebuilt Windows build from GitHub [Releases](https://github.com/yeqing17/fadb/releases) or Gitee [Releases](https://gitee.com/yeqing_17/fadb/releases). In-app one-click upgrades support both channels: downloads try Gitee first and automatically fall back to GitHub.

**Building from source** requires:

| Dependency | Notes |
| --- | --- |
| Rust 1.90 | pinned by [`rust-toolchain.toml`](rust-toolchain.toml), with rustfmt and clippy included |
| `adb` | found through `PATH`, `ANDROID_SDK_ROOT`, or `ANDROID_HOME`; alternatively set `FADB_ADB` to the direct path of the `adb` executable (highest priority; a missing path is reported prominently). If you do not have adb yet, the Devices & ADB category of the settings page links the official download page |
| Desktop build prerequisites | the usual `eframe` build dependencies on Windows |

```bash
cargo run -p fadb
```

Try the UI without a device using the fake backend (pick the variant for your shell):

```bash
# macOS / Linux / Git Bash
FADB_FAKE=1 cargo run -p fadb

# Windows PowerShell
$env:FADB_FAKE = "1"; cargo run -p fadb

# Windows cmd
set FADB_FAKE=1
cargo run -p fadb
```

## 🧪 Quality checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo build --workspace --release
```

## 📦 Releasing

Push a `v*` tag matching the workspace version, or manually run the `Release` workflow in GitHub Actions with an existing tag. The workflow validates and tests the tag, builds the Windows artifacts, generates a SHA256 manifest, and publishes them to GitHub Releases. After adding a `GITEE_TOKEN` repository secret under Actions Secrets, the same job also mirrors the standalone `.exe`, full archive, and checksum manifest to a Gitee Release. Without the secret, Gitee publishing is skipped with a warning and the GitHub release is unaffected.

See [`docs/en/release-and-update.md`](docs/en/release-and-update.md) for the full dual-host release, version synchronization, Gitee attachment upload, and in-app update design.

## 🔒 Safety

Fadb binds every structured operation to an explicit device serial and connection generation. Destructive capabilities require backend-enforced confirmation. The interactive shell is an unrestricted expert feature; arbitrary Android shell commands cannot be made safe.

## 🤝 Credits

fadb takes feature cues from [AYA](https://github.com/liriliri/aya) — thanks for proving the product path.

Android is a trademark of Google LLC; fadb is not affiliated with, or endorsed by, Google. Mirroring bundles and launches the [scrcpy](https://github.com/Genymobile/scrcpy) server (Genymobile, Apache-2.0, redistributed unmodified with credit), while the fadb client is an independent implementation; artifact versions, hashes, and licenses are recorded in [`docs/protocol-sources.md`](docs/en/protocol-sources.md).

## 📄 License

Fadb source is available under either the MIT License or Apache License 2.0, at your option. Third-party artifacts retain their own licenses and notices.
