中文 | [English](en/architecture.md)

# 架构

fadb 是一个 Windows 桌面应用（Rust + egui/eframe），通过外部 `adb` 子进程与 Android 设备通信。桌面端同时提供 library target（`pub mod runtime`），集成测试可以注入替代传输层驱动真实的命令循环。

```text
egui 桌面 (apps/fadb-desktop)
  -> 有界的类型化命令 fadb_domain::BackendCommand
后端运行时 RuntimeBridge (Tokio 线程)
  -> 设备注册表 fadb_device::DeviceRegistry
  -> 能力 crate: fadb-scrcpy / fadb-ai
  -> AdbTransport（fadb-adb::ProcessAdbTransport；fadb-test-support::FakeAdbTransport 用于测试）
  -> adb server / Android 设备
  <- 有界的类型化事件 fadb_domain::BackendEvent
```

## Crate 职责

| Crate | 职责 |
|---|---|
| `fadb`（`apps/fadb-desktop`） | egui 界面（含设置页）、面板状态与 `runtime` 模块（后端命令循环，以及文件、投屏、更新等任务的编排） |
| `fadb-domain` | 命令与事件、`DeviceTarget`（序列号 + 连接代数）、错误类型、路径等共享模型 |
| `fadb-device` | `DeviceRegistry`：对账设备快照、维护连接代数与选择状态 |
| `fadb-adb` | `AdbLocator`、`AdbTransport` 抽象与 `ProcessAdbTransport`（受控 `adb` 子进程） |
| `fadb-scrcpy` | scrcpy server 推流协议、OpenH264 解码与录制 |
| `fadb-ai` | AI 提供方抽象与 OpenAI 兼容实现 |
| `fadb-test-support` | `FakeAdbTransport`、故障注入与测试夹具 |
| `fadb-application` | 预留的应用动作与风险分级定义；桌面端目前尚未引用该 crate，应用操作直接经由 `AdbTransport` 与 `fadb-domain` 完成 |

## 规则

1. egui 线程不等待 ADB 或文件系统 I/O；命令通过有界通道（容量 64）发送给后端运行时，事件通过另一个有界通道返回。
2. 设备操作在 UI 侧携带显式序列号；需要返回设备数据或执行设备动作的命令携带 `DeviceTarget`（序列号 + 连接代数 generation）。设备重连后，旧代数的结果会被拒绝或丢弃，绑定旧目标的请求也会被拒绝。
3. 流式会话（Shell / Logcat）携带会话 ID，过期事件直接丢弃。
4. `AdbTransport` 可替换为确定性的 `FakeAdbTransport`；集成测试通过 `RuntimeBridge::spawn_with_transport` 注入。
5. 校验、风险分级、超时、取消与清理由后端负责。
6. UI 状态、持久化偏好（egui storage）与设备会话状态是互相独立的类型。
7. 设备不支持的能力显式表达，而不是编造零值。

## 运行时

- **启动**：`RuntimeBridge::spawn` 在名为 `fadb-backend` 的线程上创建 Tokio 运行时（2 个 worker 线程），运行 `run_backend` 命令循环；UI 通过 `try_send` 投递命令，并通过 `drain` 取回事件。
- **设备跟踪**：每 3 秒轮询一次设备列表，在 `DeviceRegistry::reconcile` 中对账快照并维护连接代数；设备概览等加载结果绑定 `DeviceTarget`，写入界面状态前校验目标仍属于当前选中的连接。
- **后台任务**：设备查询类命令（概览、进程、性能、应用列表与详情、目录列表、截图、布局、APK 安装、投屏取页、配对、无线调试等）在 `tokio::spawn` 的任务中执行，单个慢设备请求不再阻塞命令循环与 Shell 输入。设备列表轮询与手动刷新、Shell/Logcat 会话建立、`adb connect` / `adb disconnect` 及其后的设备列表刷新同样在后台任务中完成，结果回到控制循环后再更新设备注册表或注册会话。
- **传输适配**：受控的 `adb` 子进程负责设备列表（`adb devices -l`）、交互式 Shell（`adb shell -tt`）、截图（`adb exec-out screencap -p`）与文件传输（`adb push/pull`）等。
- **长期任务**：Shell / Logcat 由 `ShellSessionHandle` 持有，可取消并在 Drop 时结束子进程；文件传输、投屏会话与更新下载使用 `CancellationToken`，并各自定义超时（文件传输与 APK 安装为 300 秒，投屏启动为 15 秒等）。
- **应用内更新**：同时查询 GitHub 与 Gitee 的最新发行版，按版本与来源选择；下载到暂存文件并校验 SHA256，校验通过后由用户确认重启以完成替换。
- **退出清理**：`RuntimeBridge::shutdown` 取消后端任务并等待其收尾；窗口退出钩子调用它，关闭已打开的 Shell 与 Logcat 会话、取消文件传输与更新下载、等待投屏任务释放资源并移除 WebView 调试端口转发。
- **模块划分**：`apps/fadb-desktop/src/runtime.rs` 保留命令循环与会话、应用等编排；更新、投屏、WebView、AI、文件/截图操作、设备发现/连接/概览以及应用列表/详情/包操作/按键事件分别拆到 `runtime/update.rs`、`runtime/mirror.rs`、`runtime/webview.rs`、`runtime/ai.rs`、`runtime/files.rs`、`runtime/device.rs`、`runtime/applications.rs`、`runtime/diagnostics.rs`；Shell/Logcat 会话握手、注册、输入路由与输出合并拆到 `runtime/shell.rs`；后端线程启停与退出资源释放拆到 `runtime/lifecycle.rs`。桌面端 `apps/fadb-desktop/src/app.rs` 保留窗口状态、顶栏/侧栏、诊断窗口以及主框架编排；更新状态与动作、AI 助手界面、设备管理窗口、后端事件分发与窗口外观(顶栏、品牌区、侧栏导航、窗口控制按钮)分别拆到 `app/update.rs`、`app/ai.rs`、`app/device_manager.rs`、`app/events.rs`、`app/chrome.rs`；持久化偏好(存储键、端点历史、快速命令、语言映射与 AI 设置快照)拆到 `app/storage.rs`。
- **原生协议**：原生 ADB host 协议、shell-v2、sync 等不在当前路线内（见 `docs/feature-matrix.md`），设备通信统一经外部 `adb` 子进程传输。

## 工程结构

- `apps/fadb-desktop/src/lib.rs` 只重导出 `runtime` 模块供集成测试使用；`apps/fadb-desktop/src/main.rs` 通过 `mod runtime;` 复用同一份源文件构建桌面二进制。
- 核心流程的跨 crate 集成测试位于 `apps/fadb-desktop/tests/fake_backend_flows.rs`，通过注入的 `FakeAdbTransport` 驱动真实命令循环与事件流。
- Fake 传输层支持按操作单次注入失败或挂起（包括设备列举、连接/断开端点、设备概览、进程/应用/目录列表与 Shell/Logcat 建立），测试可验证慢请求不阻塞命令循环以及失败事件按原语义上报。
