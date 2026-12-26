use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;
use fadb_adb::{AdbTransport, ShellOutputChunk, ShellSessionHandle, ShellStream};
use fadb_domain::{
    AdbEndpoint, ApplicationDetails, ApplicationIconData, ApplicationMetadata, ApplicationRecord,
    BridgeError, DeviceCapabilities, DeviceDescriptor, DeviceOverview, DeviceSerial, DeviceState,
    DeviceTarget, ErrorCode, LayoutSnapshot, MdnsService, OverwritePolicy, PackageName,
    PerformanceMetrics, ProcessInfo, RemoteFileEntry, RemoteFileKind, RemotePath, ShellSize,
};
use image::{ImageEncoder, codecs::png::PngEncoder};
use tokio::sync::{Notify, RwLock, mpsc};
use tokio_util::sync::CancellationToken;

const FAKE_SHELL_WELCOME: &[u8] =
    b"\x1b[1;36mFadb fake shell\x1b[0m\r\n\x1b[32mfake-device $\x1b[0m ";
const FAKE_SHELL_INTERRUPT: &[u8] = b"^C\r\n\x1b[32mfake-device $\x1b[0m ";

#[derive(Clone, Debug)]
pub struct FakeAdbTransport {
    devices: Arc<RwLock<BTreeMap<DeviceSerial, FakeDevice>>>,
    files: Arc<RwLock<BTreeMap<RemotePath, Option<Vec<u8>>>>>,
    applications: Arc<RwLock<BTreeMap<String, FakeApplication>>>,
    forwards: Arc<std::sync::Mutex<FakeForwardLog>>,
    faults: Arc<std::sync::Mutex<BTreeMap<FakeOperation, VecDeque<FakeFault>>>>,
    shells_opened: Arc<AtomicUsize>,
    shells_closed: Arc<AtomicUsize>,
}

/// One fake-backend operation a test can inject a fault into.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum FakeOperation {
    ListDevices,
    ConnectEndpoint,
    DisconnectEndpoint,
    DeviceOverview,
    ListProcesses,
    ListApplications,
    ListDirectory,
    StartShell,
    StartLogcat,
}

/// A one-shot fault applied to the next call of a [`FakeOperation`].
#[derive(Clone, Debug)]
pub enum FakeFault {
    /// Return this error instead of the computed result.
    Fail(BridgeError),
    /// Hold the computed result until the gate is notified, then return it as
    /// if the device had answered late.
    Hold(Arc<Notify>),
}

#[derive(Debug, Default)]
struct FakeForwardLog {
    added: Vec<(DeviceSerial, u16)>,
    removed: Vec<(DeviceSerial, u16)>,
}

#[derive(Clone, Debug)]
struct FakeDevice {
    descriptor: DeviceDescriptor,
    overview: DeviceOverview,
}

#[derive(Clone, Debug)]
struct FakeApplication {
    system: bool,
    disabled: bool,
}

impl Default for FakeAdbTransport {
    fn default() -> Self {
        let serial = DeviceSerial::new("FAKE-PIXEL-001").expect("constant fake serial is valid");
        let descriptor = DeviceDescriptor {
            serial: serial.clone(),
            state: DeviceState::Online,
            product: Some("fadb_sdk".to_owned()),
            model: Some("Fadb Pixel".to_owned()),
            device: Some("virtual_device".to_owned()),
            transport_id: Some(1),
        };
        let overview = DeviceOverview {
            serial: serial.clone(),
            model: descriptor.model.clone(),
            manufacturer: Some("Fadb Labs".to_owned()),
            brand: Some("Fadb".to_owned()),
            android_version: Some("16".to_owned()),
            api_level: Some(36),
            abi: Some("x86_64".to_owned()),
            soc: Some("Bakso Series 3".to_owned()),
            cpu_cores: Some(8),
            kernel_version: Some("6.6.30-android16".to_owned()),
            screen_physical: Some("1080x2400".to_owned()),
            screen_density: Some("440".to_owned()),
            screen_override: None,
            font_scale: Some("1.0".to_owned()),
            wifi_ssid: Some("fadb-lab".to_owned()),
            ip_address: Some("192.168.1.42".to_owned()),
            mac_address: Some("02:11:5a:be:ef:33".to_owned()),
            battery_percent: Some(84),
            memory_total_kib: Some(8 * 1024 * 1024),
            storage_total_kib: Some(128 * 1024 * 1024),
            storage_used_kib: Some(37 * 1024 * 1024),
            capabilities: DeviceCapabilities::basic_online(),
        };
        let files = BTreeMap::from([
            (RemotePath::new("/").expect("valid path"), None),
            (RemotePath::new("/sdcard").expect("valid path"), None),
            (
                RemotePath::new("/sdcard/Download").expect("valid path"),
                None,
            ),
            (
                RemotePath::new("/sdcard/Download/example.txt").expect("valid path"),
                Some(b"Fadb fake file\n".to_vec()),
            ),
            (
                RemotePath::new("/sdcard/示例 文件.txt").expect("valid path"),
                Some("Unicode file\n".as_bytes().to_vec()),
            ),
        ]);
        let application = |package: &str, system: bool, disabled: bool| {
            (package.to_owned(), FakeApplication { system, disabled })
        };
        let applications = BTreeMap::from([
            application("com.android.chrome", true, false),
            application("com.android.settings", true, false),
            application("com.google.android.gms", true, false),
            application("com.android.webview", true, true),
            application("com.fadb.demo", false, false),
            application("com.example.notes", false, false),
            application("com.example.podcast", false, true),
            application("org.mozilla.firefox", false, false),
            application("com.tencent.mm", false, false),
        ]);
        Self {
            devices: Arc::new(RwLock::new(BTreeMap::from([(
                serial,
                FakeDevice {
                    descriptor,
                    overview,
                },
            )]))),
            files: Arc::new(RwLock::new(files)),
            applications: Arc::new(RwLock::new(applications)),
            forwards: Arc::new(std::sync::Mutex::new(FakeForwardLog::default())),
            faults: Arc::new(std::sync::Mutex::new(BTreeMap::new())),
            shells_opened: Arc::new(AtomicUsize::new(0)),
            shells_closed: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl FakeAdbTransport {
    /// Queues a one-shot fault for the next call of `operation`. Queued faults
    /// are consumed in order.
    pub fn inject_fault(&self, operation: FakeOperation, fault: FakeFault) {
        if let Ok(mut faults) = self.faults.lock() {
            faults.entry(operation).or_default().push_back(fault);
        }
    }

    fn take_fault(&self, operation: FakeOperation) -> Option<FakeFault> {
        self.faults
            .lock()
            .ok()
            .and_then(|mut faults| faults.get_mut(&operation).and_then(VecDeque::pop_front))
    }

    /// Applies a queued fault to an operation's computed result.
    async fn finish_operation<T>(
        &self,
        operation: FakeOperation,
        result: Result<T, BridgeError>,
    ) -> Result<T, BridgeError> {
        match self.take_fault(operation) {
            Some(FakeFault::Fail(error)) => Err(error),
            Some(FakeFault::Hold(gate)) => {
                gate.notified().await;
                result
            }
            None => result,
        }
    }

    /// Local ports passed to [`AdbTransport::forward_port`], in call order.
    pub fn forwarded_ports(&self) -> Vec<u16> {
        self.forwards
            .lock()
            .map(|log| log.added.iter().map(|(_, port)| *port).collect())
            .unwrap_or_default()
    }

    /// Local ports passed to [`AdbTransport::remove_forward`], in call order.
    pub fn removed_forward_ports(&self) -> Vec<u16> {
        self.forwards
            .lock()
            .map(|log| log.removed.iter().map(|(_, port)| *port).collect())
            .unwrap_or_default()
    }

    /// `(serial, port)` pairs passed to [`AdbTransport::remove_forward`], in call order.
    pub fn removed_forwards(&self) -> Vec<(DeviceSerial, u16)> {
        self.forwards
            .lock()
            .map(|log| log.removed.clone())
            .unwrap_or_default()
    }

    /// Number of interactive shells handed out by [`AdbTransport::start_shell`].
    pub fn opened_shells(&self) -> usize {
        self.shells_opened.load(Ordering::SeqCst)
    }

    /// Number of interactive shell tasks that have finished, whether because
    /// the client closed them or because the shell exited on its own.
    pub fn closed_shells(&self) -> usize {
        self.shells_closed.load(Ordering::SeqCst)
    }

    pub async fn set_state(
        &self,
        serial: &DeviceSerial,
        state: DeviceState,
    ) -> Result<(), BridgeError> {
        let mut devices = self.devices.write().await;
        let device = devices.get_mut(serial).ok_or_else(|| {
            BridgeError::new(
                ErrorCode::DeviceNotFound,
                "device.not_found",
                serial.redacted(),
            )
        })?;
        device.descriptor.state = state;
        Ok(())
    }

    pub async fn add_device(&self, descriptor: DeviceDescriptor, overview: DeviceOverview) {
        self.devices.write().await.insert(
            descriptor.serial.clone(),
            FakeDevice {
                descriptor,
                overview,
            },
        );
    }

    pub async fn remove_device(&self, serial: &DeviceSerial) {
        self.devices.write().await.remove(serial);
    }

    async fn online_device(&self, serial: &DeviceSerial) -> Result<(), BridgeError> {
        let devices = self.devices.read().await;
        let device = devices.get(serial).ok_or_else(|| {
            BridgeError::new(
                ErrorCode::DeviceNotFound,
                "device.not_found",
                serial.redacted(),
            )
        })?;
        if device.descriptor.state.is_online() {
            Ok(())
        } else {
            Err(BridgeError::new(
                ErrorCode::DeviceUnavailable,
                "device.unavailable",
                serial.redacted(),
            ))
        }
    }

    async fn fake_directory(
        &self,
        serial: &DeviceSerial,
        path: &RemotePath,
    ) -> Result<Vec<RemoteFileEntry>, BridgeError> {
        self.online_device(serial).await?;
        let files = self.files.read().await;
        if !files.contains_key(path) {
            return Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.path_not_found",
                path.to_string(),
            ));
        }
        if files.get(path).and_then(Option::as_ref).is_some() {
            return Err(BridgeError::invalid_input("file.not_directory"));
        }
        let prefix = if path.as_str() == "/" {
            "/".to_owned()
        } else {
            format!("{}/", path.as_str())
        };
        let mut entries = Vec::new();
        for (entry_path, content) in files.iter() {
            let rest = entry_path
                .as_str()
                .strip_prefix(&prefix)
                .unwrap_or_default();
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            entries.push(RemoteFileEntry {
                path: entry_path.clone(),
                name: rest.to_owned(),
                kind: if content.is_some() {
                    RemoteFileKind::File
                } else {
                    RemoteFileKind::Directory
                },
                target_kind: None,
                size_bytes: content.as_ref().map(|bytes| bytes.len() as u64),
                modified_unix_seconds: None,
                permissions: None,
            });
        }
        Ok(entries)
    }

    /// A deterministic gradient tile so icon-grid layouts render stable
    /// fixtures; real transports decode the APK's launcher icon instead.
    #[allow(clippy::unused_self)]
    fn fake_icon(&self, package: &PackageName) -> ApplicationIconData {
        let hash = package
            .as_str()
            .bytes()
            .fold(2_166_136_261_u32, |acc, byte| {
                acc.wrapping_mul(16_777_619).wrapping_add(u32::from(byte))
            });
        let (width, height) = (48_u32, 48_u32);
        let hue_a = hash & 0xFF;
        let hue_b = (hash >> 8) & 0xFF;
        let mut rgba = Vec::with_capacity(usize::try_from(width * height).expect("fits") * 4);
        for row in 0..height {
            for column in 0..width {
                let blend = (row + column) * 255 / (width + height - 2);
                // Blend from hue_a toward hue_b without u32 underflow when
                // hue_b < hue_a.
                let value = if hue_b >= hue_a {
                    hue_a + (hue_b - hue_a) * blend / 255
                } else {
                    hue_a - (hue_a - hue_b) * blend / 255
                };
                rgba.push(u8::try_from(value).unwrap_or(128));
                rgba.push(u8::try_from(hue_b).unwrap_or(128));
                rgba.push(u8::try_from(255 - hue_a).unwrap_or(128));
                rgba.push(255);
            }
        }
        ApplicationIconData {
            width,
            height,
            rgba,
        }
    }

    /// Realistic, deterministic labels for the fixture catalogue; fall back to
    /// the final package segment for packages without one, like the real UI.
    #[allow(clippy::unused_self)]
    fn fake_label(&self, package: &PackageName) -> Option<String> {
        let label = match package.as_str() {
            "com.android.chrome" => "Chrome",
            "com.android.settings" => "Settings",
            "com.google.android.gms" => "Google Play services",
            "com.android.webview" => "Android System WebView",
            "com.fadb.demo" => "Fadb Demo",
            "com.example.notes" => "Notes",
            "com.example.podcast" => "Podcasts",
            "org.mozilla.firefox" => "Firefox",
            "com.tencent.mm" => "WeChat",
            _ => return None,
        };
        Some(label.to_owned())
    }

    /// The device must be online and the package installed for an action to
    /// succeed — mirroring what real `pm`/`am` calls would report.
    async fn require_application(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<(), BridgeError> {
        self.online_device(serial).await?;
        let applications = self.applications.read().await;
        if applications.contains_key(package.as_str()) {
            Ok(())
        } else {
            Err(BridgeError::new(
                ErrorCode::DeviceNotFound,
                "application.not_found",
                package.to_string(),
            ))
        }
    }
}

async fn run_fake_shell(
    mut input: mpsc::Receiver<Vec<u8>>,
    output: mpsc::Sender<ShellOutputChunk>,
    cancellation: CancellationToken,
) -> Result<Option<i32>, BridgeError> {
    send_shell_output(&output, FAKE_SHELL_WELCOME).await?;
    let mut command = Vec::new();
    loop {
        tokio::select! {
            () = cancellation.cancelled() => return Ok(Some(0)),
            bytes = input.recv() => {
                let Some(bytes) = bytes else { return Ok(Some(0)) };
                let mut segment_start = 0;
                let mut exit_requested = false;
                for (index, byte) in bytes.iter().copied().enumerate() {
                    if byte == 0x03 {
                        send_shell_output(&output, &bytes[segment_start..index]).await?;
                        send_shell_output(&output, FAKE_SHELL_INTERRUPT).await?;
                        command.clear();
                        segment_start = index + 1;
                    } else {
                        command.push(byte);
                        if matches!(byte, b'\r' | b'\n') {
                            exit_requested |= command
                                .strip_suffix(&[byte])
                                .is_some_and(|line| line == b"exit");
                            command.clear();
                        }
                    }
                }
                send_shell_output(&output, &bytes[segment_start..]).await?;
                if exit_requested {
                    return Ok(Some(0));
                }
            }
        }
    }
}

fn fake_screenshot_png() -> Result<Vec<u8>, BridgeError> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            &[0x24, 0x9d, 0xd8, 0xff],
            1,
            1,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| {
            BridgeError::new(
                ErrorCode::Internal,
                "fake.screenshot.encode_failed",
                error.to_string(),
            )
        })?;
    Ok(png)
}

async fn send_shell_output(
    output: &mpsc::Sender<ShellOutputChunk>,
    bytes: &[u8],
) -> Result<(), BridgeError> {
    if bytes.is_empty() {
        return Ok(());
    }
    output
        .send(ShellOutputChunk {
            stream: ShellStream::Stdout,
            bytes: bytes.to_vec(),
        })
        .await
        .map_err(|_| {
            BridgeError::new(
                ErrorCode::Internal,
                "fake.shell.output_closed",
                "fake shell output receiver closed",
            )
        })
}

#[async_trait]
impl AdbTransport for FakeAdbTransport {
    async fn version(&self) -> Result<String, BridgeError> {
        Ok("Fadb fake ADB 0.1".to_owned())
    }

    async fn list_devices(&self) -> Result<Vec<DeviceDescriptor>, BridgeError> {
        let result: Result<Vec<DeviceDescriptor>, BridgeError> = async {
            Ok(self
                .devices
                .read()
                .await
                .values()
                .map(|device| device.descriptor.clone())
                .collect())
        }
        .await;
        self.finish_operation(FakeOperation::ListDevices, result)
            .await
    }

    async fn connect_endpoint(&self, endpoint: &AdbEndpoint) -> Result<String, BridgeError> {
        let result = Ok(format!("connected to {}", endpoint.adb_target()));
        self.finish_operation(FakeOperation::ConnectEndpoint, result)
            .await
    }

    async fn disconnect_endpoint(&self, endpoint: &AdbEndpoint) -> Result<String, BridgeError> {
        let result = Ok(format!("disconnected {}", endpoint.adb_target()));
        self.finish_operation(FakeOperation::DisconnectEndpoint, result)
            .await
    }

    async fn device_overview(&self, serial: &DeviceSerial) -> Result<DeviceOverview, BridgeError> {
        let result: Result<DeviceOverview, BridgeError> = async {
            let devices = self.devices.read().await;
            let device = devices.get(serial).ok_or_else(|| {
                BridgeError::new(
                    ErrorCode::DeviceNotFound,
                    "device.not_found",
                    serial.redacted(),
                )
            })?;
            if !device.descriptor.state.is_online() {
                return Err(BridgeError::new(
                    ErrorCode::DeviceUnavailable,
                    "device.unavailable",
                    serial.redacted(),
                ));
            }
            Ok(device.overview.clone())
        }
        .await;
        self.finish_operation(FakeOperation::DeviceOverview, result)
            .await
    }

    async fn list_processes(&self, serial: &DeviceSerial) -> Result<Vec<ProcessInfo>, BridgeError> {
        let result: Result<Vec<ProcessInfo>, BridgeError> = async {
            self.online_device(serial).await?;
            Ok(vec![
                ProcessInfo {
                    pid: 1,
                    name: "init".to_owned(),
                    user: Some("root".to_owned()),
                    state: Some("S".to_owned()),
                    cpu_percent: Some(0.3),
                    memory_percent: Some(0.2),
                    resident_memory_kib: Some(4096),
                },
                ProcessInfo {
                    pid: 4242,
                    name: "com.fadb.fake".to_owned(),
                    user: Some("u0_a123".to_owned()),
                    state: Some("R".to_owned()),
                    cpu_percent: Some(8.7),
                    memory_percent: Some(1.4),
                    resident_memory_kib: Some(32 * 1024),
                },
            ])
        }
        .await;
        self.finish_operation(FakeOperation::ListProcesses, result)
            .await
    }

    async fn list_applications(
        &self,
        serial: &DeviceSerial,
    ) -> Result<Vec<ApplicationRecord>, BridgeError> {
        let result: Result<Vec<ApplicationRecord>, BridgeError> = async {
            self.online_device(serial).await?;
            let applications = self.applications.read().await;
            let mut records = applications
                .iter()
                .map(|(package, application)| ApplicationRecord {
                    package: PackageName::new(package).expect("fake package names are valid"),
                    system: application.system,
                    disabled: application.disabled,
                })
                .collect::<Vec<_>>();
            records.sort_by(|left, right| {
                left.system
                    .cmp(&right.system)
                    .then_with(|| left.package.cmp(&right.package))
            });
            Ok(records)
        }
        .await;
        self.finish_operation(FakeOperation::ListApplications, result)
            .await
    }

    async fn application_details(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<ApplicationDetails, BridgeError> {
        self.online_device(serial).await?;
        let applications = self.applications.read().await;
        let Some(application) = applications.get(package.as_str()) else {
            return Err(BridgeError::new(
                ErrorCode::DeviceNotFound,
                "application.not_found",
                package.to_string(),
            ));
        };
        Ok(ApplicationDetails {
            package: package.clone(),
            version_name: Some("1.4.2".to_owned()),
            version_code: Some(142_003),
            min_sdk: Some(24),
            target_sdk: Some(34),
            first_install_time: Some("2024-01-05 09:12:00".to_owned()),
            last_update_time: Some("2025-06-30 18:40:11".to_owned()),
            installer: (!application.system).then(|| "com.android.vending".to_owned()),
            apk_path: Some(if application.system {
                format!("/system/app/{}/base.apk", package.as_str())
            } else {
                format!("/data/app/~~demo/{}/base.apk", package.as_str())
            }),
            permissions: vec![
                "android.permission.INTERNET".to_owned(),
                "android.permission.FOREGROUND_SERVICE".to_owned(),
            ],
        })
    }

    async fn launch_application(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<(), BridgeError> {
        self.require_application(serial, package).await
    }

    async fn send_key_event(
        &self,
        _serial: &DeviceSerial,
        _keycode: u32,
    ) -> Result<(), BridgeError> {
        Ok(())
    }

    async fn force_stop_application(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<(), BridgeError> {
        self.require_application(serial, package).await
    }

    async fn clear_application_data(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<(), BridgeError> {
        self.require_application(serial, package).await
    }

    async fn set_application_frozen(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
        frozen: bool,
    ) -> Result<(), BridgeError> {
        self.require_application(serial, package).await?;
        let mut applications = self.applications.write().await;
        if let Some(application) = applications.get_mut(package.as_str()) {
            application.disabled = frozen;
        }
        Ok(())
    }

    async fn uninstall_application(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<(), BridgeError> {
        self.require_application(serial, package).await?;
        self.applications.write().await.remove(package.as_str());
        Ok(())
    }

    async fn application_metadata(
        &self,
        serial: &DeviceSerial,
        package: &PackageName,
    ) -> Result<Option<ApplicationMetadata>, BridgeError> {
        self.require_application(serial, package).await?;
        Ok(Some(ApplicationMetadata {
            label: self.fake_label(package),
            icon: Some(self.fake_icon(package)),
        }))
    }

    async fn performance_metrics(
        &self,
        serial: &DeviceSerial,
    ) -> Result<PerformanceMetrics, BridgeError> {
        self.online_device(serial).await?;
        Ok(PerformanceMetrics {
            cpu_usage_percent: Some(23.0),
            load_average_1m: Some(0.42),
            memory_total_kib: Some(8 * 1024 * 1024),
            memory_available_kib: Some(5 * 1024 * 1024),
            storage_total_kib: Some(128 * 1024 * 1024),
            storage_used_kib: Some(37 * 1024 * 1024),
            battery_percent: Some(84),
        })
    }

    async fn start_shell(
        &self,
        serial: &DeviceSerial,
        _size: ShellSize,
    ) -> Result<ShellSessionHandle, BridgeError> {
        self.online_device(serial).await?;
        let closed = Arc::clone(&self.shells_closed);
        let handle =
            ShellSessionHandle::from_handler(move |input, output, cancellation| async move {
                let result = run_fake_shell(input, output, cancellation).await;
                closed.fetch_add(1, Ordering::SeqCst);
                result
            });
        let handle = self
            .finish_operation(FakeOperation::StartShell, Ok(handle))
            .await?;
        self.shells_opened.fetch_add(1, Ordering::SeqCst);
        Ok(handle)
    }

    async fn capture_screenshot(&self, serial: &DeviceSerial) -> Result<Vec<u8>, BridgeError> {
        self.online_device(serial).await?;
        fake_screenshot_png()
    }

    async fn list_directory(
        &self,
        serial: &DeviceSerial,
        path: &RemotePath,
    ) -> Result<Vec<RemoteFileEntry>, BridgeError> {
        let result = self.fake_directory(serial, path).await;
        self.finish_operation(FakeOperation::ListDirectory, result)
            .await
    }

    async fn push_file(
        &self,
        serial: &DeviceSerial,
        local_path: &Path,
        remote_path: &RemotePath,
        overwrite: OverwritePolicy,
        cancellation: CancellationToken,
    ) -> Result<(), BridgeError> {
        if cancellation.is_cancelled() {
            return Err(BridgeError::new(
                ErrorCode::Cancelled,
                "file.cancelled",
                "file operation cancelled",
            ));
        }
        self.online_device(serial).await?;
        let bytes = tokio::fs::read(local_path).await.map_err(|error| {
            BridgeError::new(
                ErrorCode::PathNotFound,
                "file.local_source_missing",
                error.to_string(),
            )
        })?;
        let mut files = self.files.write().await;
        if files.get(remote_path).is_some_and(Option::is_none) {
            return Err(BridgeError::invalid_input("file.remote_is_directory"));
        }
        if files.contains_key(remote_path) && overwrite == OverwritePolicy::Deny {
            return Err(BridgeError::new(
                ErrorCode::AlreadyExists,
                "file.remote_exists",
                remote_path.to_string(),
            ));
        }
        files.insert(remote_path.clone(), Some(bytes));
        Ok(())
    }

    async fn pull_file(
        &self,
        serial: &DeviceSerial,
        remote_path: &RemotePath,
        local_path: &Path,
        overwrite: OverwritePolicy,
        cancellation: CancellationToken,
    ) -> Result<(), BridgeError> {
        if cancellation.is_cancelled() {
            return Err(BridgeError::new(
                ErrorCode::Cancelled,
                "file.cancelled",
                "file operation cancelled",
            ));
        }
        self.online_device(serial).await?;
        let files = self.files.read().await;
        let Some(content) = files.get(remote_path).and_then(Option::as_ref) else {
            return Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.remote_not_file",
                remote_path.to_string(),
            ));
        };
        if tokio::fs::try_exists(local_path).await.unwrap_or(false)
            && overwrite == OverwritePolicy::Deny
        {
            return Err(BridgeError::new(
                ErrorCode::AlreadyExists,
                "file.local_exists",
                local_path.display().to_string(),
            ));
        }
        tokio::fs::write(local_path, content)
            .await
            .map_err(|error| {
                BridgeError::new(
                    ErrorCode::AdbFailed,
                    "file.local_write_failed",
                    error.to_string(),
                )
            })
    }

    async fn create_directory(
        &self,
        serial: &DeviceSerial,
        path: &RemotePath,
    ) -> Result<(), BridgeError> {
        self.online_device(serial).await?;
        let mut files = self.files.write().await;
        if files.contains_key(path) {
            return Err(BridgeError::new(
                ErrorCode::AlreadyExists,
                "file.remote_exists",
                path.to_string(),
            ));
        }
        if !files.get(&path.parent()).is_some_and(Option::is_none) {
            return Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.parent_missing",
                path.parent().to_string(),
            ));
        }
        files.insert(path.clone(), None);
        Ok(())
    }

    async fn rename_entry(
        &self,
        serial: &DeviceSerial,
        source: &RemotePath,
        destination: &RemotePath,
    ) -> Result<(), BridgeError> {
        self.online_device(serial).await?;
        if source.as_str() == "/" || source == destination {
            return Err(BridgeError::invalid_input("file.rename_invalid"));
        }
        let mut files = self.files.write().await;
        if !files.contains_key(source) {
            return Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.path_not_found",
                source.to_string(),
            ));
        }
        if files.contains_key(destination) {
            return Err(BridgeError::new(
                ErrorCode::AlreadyExists,
                "file.remote_exists",
                destination.to_string(),
            ));
        }
        if !files
            .get(&destination.parent())
            .is_some_and(Option::is_none)
        {
            return Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.parent_missing",
                destination.parent().to_string(),
            ));
        }
        let prefix = format!("{}/", source.as_str());
        let moved = files
            .iter()
            .filter(|(path, _)| *path == source || path.as_str().starts_with(&prefix))
            .map(|(path, content)| (path.clone(), content.clone()))
            .collect::<Vec<_>>();
        for (path, _) in &moved {
            files.remove(path);
        }
        for (path, content) in moved {
            let suffix = path
                .as_str()
                .strip_prefix(source.as_str())
                .unwrap_or_default();
            let new_path = RemotePath::new(format!("{}{suffix}", destination.as_str()))?;
            files.insert(new_path, content);
        }
        Ok(())
    }

    async fn delete_file(
        &self,
        serial: &DeviceSerial,
        path: &RemotePath,
    ) -> Result<(), BridgeError> {
        self.online_device(serial).await?;
        let mut files = self.files.write().await;
        let directory_prefix = format!("{}/", path.as_str().trim_end_matches('/'));
        match files.get(path) {
            Some(Some(_)) => {
                files.remove(path);
                Ok(())
            }
            Some(None) => {
                files.retain(|entry, _| {
                    entry != path && !entry.as_str().starts_with(&directory_prefix)
                });
                files.remove(path);
                Ok(())
            }
            None => Err(BridgeError::new(
                ErrorCode::PathNotFound,
                "file.path_not_found",
                path.to_string(),
            )),
        }
    }

    async fn start_logcat(&self, serial: &DeviceSerial) -> Result<ShellSessionHandle, BridgeError> {
        self.online_device(serial).await?;
        let handle = ShellSessionHandle::from_handler(
            |mut input: mpsc::Receiver<Vec<u8>>,
             output: mpsc::Sender<ShellOutputChunk>,
             cancellation: CancellationToken| async move {
                // A canned "recent log" line set per severity, then the stream
                // idles until cancelled — mirroring a real logcat session.
                for line in [
                    "08-29 10:00:01.100  1000  1000 I ActivityTaskManager: Displayed com.example/.Main",
                    "08-29 10:00:01.200  1000  1001 D BluetoothAdapter: isLeEnabled(): true",
                    "08-29 10:00:01.300 10042 10042 W View: requestLayout() improperly called",
                    "08-29 10:00:01.400  3193  3250 E AndroidRuntime: FATAL EXCEPTION: main",
                    "08-29 10:00:01.500  3193  3193 V FakeTag: verbose line",
                ] {
                    tokio::select! {
                        () = cancellation.cancelled() => return Ok(Some(0)),
                        result = send_shell_output(&output, line.as_bytes()) => result?,
                        () = tokio::time::sleep(std::time::Duration::from_millis(20)) => {}
                    }
                }
                loop {
                    tokio::select! {
                        () = cancellation.cancelled() => return Ok(Some(0)),
                        bytes = input.recv() => {
                            if bytes.is_none() {
                                return Ok(Some(0));
                            }
                        }
                    }
                }
            },
        );
        self.finish_operation(FakeOperation::StartLogcat, Ok(handle))
            .await
    }

    async fn dump_layout(&self, serial: &DeviceSerial) -> Result<LayoutSnapshot, BridgeError> {
        self.online_device(serial).await?;
        let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example" bounds="[0,0][1080,2400]">
    <node index="1" text="Fadb" resource-id="com.example:id/title" class="android.widget.TextView" package="com.example" clickable="true" enabled="true" bounds="[24,96][540,192]" />
    <node index="2" text="" resource-id="" class="android.widget.Button" package="com.example" clickable="true" enabled="false" bounds="[24,200][1056,296]" />
  </node>
</hierarchy>"#;
        let root = fadb_adb::parse_hierarchy(xml).map_err(|error| {
            BridgeError::new(
                ErrorCode::Internal,
                "layout.parse_failed",
                error.to_string(),
            )
        })?;
        Ok(LayoutSnapshot {
            target: DeviceTarget::new(serial.clone(), 1),
            root,
            raw_xml: xml.to_owned(),
            captured_at_unix_seconds: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        })
    }

    async fn list_webview_sockets(
        &self,
        serial: &DeviceSerial,
    ) -> Result<Vec<String>, BridgeError> {
        self.online_device(serial).await?;
        Ok(vec!["com.android.chrome_devtools_remote".to_owned()])
    }

    async fn forward_port(
        &self,
        serial: &DeviceSerial,
        port: u16,
        _socket: &str,
    ) -> Result<(), BridgeError> {
        self.online_device(serial).await?;
        if let Ok(mut log) = self.forwards.lock() {
            log.added.push((serial.clone(), port));
        }
        Ok(())
    }

    async fn remove_forward(&self, serial: &DeviceSerial, port: u16) -> Result<(), BridgeError> {
        self.online_device(serial).await?;
        if let Ok(mut log) = self.forwards.lock() {
            log.removed.push((serial.clone(), port));
        }
        Ok(())
    }

    async fn install_apk(
        &self,
        serial: &DeviceSerial,
        _apk_path: &std::path::Path,
    ) -> Result<(), BridgeError> {
        self.online_device(serial).await
    }

    async fn pair_device(&self, host: &str, _port: u16, code: &str) -> Result<(), BridgeError> {
        if host.trim().is_empty() || !(6..=8).contains(&code.len()) {
            return Err(BridgeError::invalid_input("wireless.pair_invalid"));
        }
        Ok(())
    }

    async fn enable_tcpip(&self, serial: &DeviceSerial, _port: u16) -> Result<(), BridgeError> {
        self.online_device(serial).await
    }

    async fn mdns_services(&self) -> Result<Vec<MdnsService>, BridgeError> {
        Ok(vec![MdnsService {
            name: "Fake_Pixel_9a".to_owned(),
            service_type: "_adb-tls-connect._tcp".to_owned(),
            address: "192.168.1.20:5555".to_owned(),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fake_supports_state_changes() {
        let fake = FakeAdbTransport::default();
        let serial = fake_serial();
        fake.set_state(&serial, DeviceState::Unauthorized)
            .await
            .expect("state change succeeds");
        let devices = fake.list_devices().await.expect("list succeeds");
        assert_eq!(devices[0].state, DeviceState::Unauthorized);
        assert!(fake.device_overview(&serial).await.is_err());
        assert!(
            fake.start_shell(
                &serial,
                ShellSize::new(80, 24).expect("valid terminal size")
            )
            .await
            .is_err()
        );
        assert!(fake.capture_screenshot(&serial).await.is_err());
    }

    #[tokio::test]
    async fn fake_applications_support_listing_and_actions() {
        let fake = FakeAdbTransport::default();
        let serial = fake_serial();

        let apps = fake
            .list_applications(&serial)
            .await
            .expect("list succeeds");
        assert!(
            apps.iter()
                .any(|app| app.package.as_str() == "com.example.notes" && !app.system)
        );
        assert!(apps.iter().any(|app| app.system));
        assert!(
            apps.iter()
                .any(|app| app.package.as_str() == "com.example.podcast" && app.disabled)
        );

        let package = PackageName::new("com.example.podcast").expect("valid package");
        fake.set_application_frozen(&serial, &package, false)
            .await
            .expect("unfreeze succeeds");
        let apps = fake
            .list_applications(&serial)
            .await
            .expect("relist succeeds");
        let podcast = apps
            .iter()
            .find(|app| app.package == package)
            .expect("package still listed");
        assert!(!podcast.disabled);

        let details = fake
            .application_details(&serial, &package)
            .await
            .expect("details succeed");
        assert_eq!(details.package, package);
        assert_eq!(details.version_name.as_deref(), Some("1.4.2"));

        let metadata = fake
            .application_metadata(&serial, &package)
            .await
            .expect("metadata succeeds")
            .expect("fake metadata present");
        assert_eq!(metadata.label.as_deref(), Some("Podcasts"));
        let icon = metadata.icon.expect("fake icon present");
        assert_eq!((icon.width, icon.height), (48, 48));
        assert_eq!(icon.rgba.len(), 48 * 48 * 4);
        let again = fake
            .application_metadata(&serial, &package)
            .await
            .expect("metadata succeeds")
            .expect("fake metadata present")
            .icon
            .expect("fake icon present");
        assert_eq!(icon.rgba, again.rgba);

        fake.uninstall_application(&serial, &package)
            .await
            .expect("uninstall succeeds");
        assert!(fake.application_metadata(&serial, &package).await.is_err());
        assert!(fake.application_details(&serial, &package).await.is_err());
        assert!(fake.launch_application(&serial, &package).await.is_err());
    }

    #[tokio::test]
    async fn fake_shell_welcomes_echoes_interrupts_and_exits() {
        let fake = FakeAdbTransport::default();
        let mut shell = fake
            .start_shell(
                &fake_serial(),
                ShellSize::new(80, 24).expect("valid terminal size"),
            )
            .await
            .expect("shell starts");

        assert_eq!(next_output(&mut shell).await, FAKE_SHELL_WELCOME);
        shell
            .input()
            .send(b"hello".to_vec())
            .await
            .expect("input accepted");
        assert_eq!(next_output(&mut shell).await, b"hello");
        shell
            .input()
            .send(vec![0x03])
            .await
            .expect("interrupt accepted");
        assert_eq!(next_output(&mut shell).await, FAKE_SHELL_INTERRUPT);
        shell
            .input()
            .send(b"exit\n".to_vec())
            .await
            .expect("exit accepted");
        assert_eq!(next_output(&mut shell).await, b"exit\n");
        assert_eq!(shell.close().await.expect("shell closes"), Some(0));
    }

    #[tokio::test]
    async fn fake_shell_close_stops_persistent_session() {
        let fake = FakeAdbTransport::default();
        let mut shell = fake
            .start_shell(
                &fake_serial(),
                ShellSize::new(80, 24).expect("valid terminal size"),
            )
            .await
            .expect("shell starts");
        assert_eq!(next_output(&mut shell).await, FAKE_SHELL_WELCOME);
        assert_eq!(shell.close().await.expect("shell closes"), Some(0));
    }

    #[tokio::test]
    async fn fake_screenshot_is_a_decodable_png() {
        let fake = FakeAdbTransport::default();
        let png = fake
            .capture_screenshot(&fake_serial())
            .await
            .expect("screenshot succeeds");
        assert_eq!(
            png,
            fake.capture_screenshot(&fake_serial())
                .await
                .expect("second screenshot succeeds")
        );
        let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .expect("screenshot is valid PNG");
        assert_eq!((image.width(), image.height()), (1, 1));
    }

    fn fake_serial() -> DeviceSerial {
        DeviceSerial::new("FAKE-PIXEL-001").expect("valid serial")
    }

    async fn next_output(shell: &mut ShellSessionHandle) -> Vec<u8> {
        let chunk = shell.output_mut().recv().await.expect("shell emits output");
        assert_eq!(chunk.stream, ShellStream::Stdout);
        chunk.bytes
    }
}
