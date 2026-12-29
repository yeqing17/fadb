use fadb_domain::BridgeError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    English,
    Chinese,
}

#[allow(clippy::match_same_arms, clippy::too_many_lines)]
pub fn text(language: Language, key: &str) -> &'static str {
    match (language, key) {
        (Language::Chinese, "overview") => "概览",
        (Language::Chinese, "navigation_collapse") => "收起导航",
        (Language::Chinese, "navigation_expand") => "展开导航",
        (Language::Chinese, "overview_na") => "暂无",
        (Language::Chinese, "overview_copy_hint") => "点击复制",
        (Language::Chinese, "copied") => "已复制",
        (Language::Chinese, "overview_not_loaded") => "概览数据尚未加载，点击顶部「刷新」获取。",
        (Language::Chinese, "overview_unauthorized") => "请在设备上允许 USB 调试授权，然后刷新。",
        (Language::Chinese, "overview_offline") => "设备处于离线状态，请重新连接或重启 ADB。",
        (Language::Chinese, "overview_unknown_state") => "设备处于不受支持的 ADB 状态。",
        (Language::Chinese, "overview_cpu_cores") => "核",
        (Language::Chinese, "overview_field_name") => "名称",
        (Language::Chinese, "overview_field_brand") => "品牌",
        (Language::Chinese, "overview_field_model") => "型号",
        (Language::Chinese, "overview_field_serial") => "序列号",
        (Language::Chinese, "overview_field_android") => "Android 版本",
        (Language::Chinese, "overview_field_kernel") => "内核版本",
        (Language::Chinese, "overview_field_cpu") => "处理器",
        (Language::Chinese, "overview_field_memory") => "内存",
        (Language::Chinese, "overview_field_storage") => "存储",
        (Language::Chinese, "overview_field_battery") => "电量",
        (Language::Chinese, "overview_field_physical") => "物理分辨率",
        (Language::Chinese, "overview_field_resolution") => "分辨率",
        (Language::Chinese, "overview_field_font") => "字体缩放",
        (Language::Chinese, "overview_field_wifi") => "Wi-Fi",
        (Language::Chinese, "overview_field_ip") => "IP 地址",
        (Language::Chinese, "overview_field_mac") => "MAC 地址",
        (Language::Chinese, "files") => "文件",
        (Language::Chinese, "applications") => "应用",
        (Language::Chinese, "processes") => "进程",
        (Language::Chinese, "performance") => "性能",
        (Language::Chinese, "shell") => "终端",
        (Language::Chinese, "layout") => "布局",
        (Language::Chinese, "screenshot") => "截图",
        (Language::Chinese, "logcat") => "日志",
        (Language::Chinese, "webview") => "网页",
        (Language::Chinese, "select_device") => "选择设备",
        (Language::Chinese, "no_device") => "未连接设备",
        (Language::Chinese, "refresh") => "刷新",
        (Language::Chinese, "stop") => "停止",
        (Language::Chinese, "start") => "开始",
        (Language::Chinese, "device_manager") => "设备管理",
        (Language::Chinese, "diagnostics") => "ADB 信息",
        (Language::Chinese, "appearance") => "外观",
        (Language::Chinese, "theme") => "主题",
        (Language::Chinese, "language") => "语言",
        (Language::Chinese, "open") => "打开",
        (Language::Chinese, "details") => "详情",
        (Language::Chinese, "hide") => "收起",
        (Language::Chinese, "adb_executable") => "ADB 可执行文件",
        (Language::Chinese, "adb.fadb_adb_invalid") => "环境变量 FADB_ADB 指向的文件不存在",
        (Language::Chinese, "adb_download") => "官方下载",
        (Language::Chinese, "adb_download_link") => "Android 开发者网站",
        (Language::Chinese, "version") => "版本",
        (Language::Chinese, "detected_devices") => "已检测到的设备",
        (Language::Chinese, "unknown") => "未知",
        (Language::Chinese, "adb_not_available") => "不可用；可能启用了模拟数据",
        (Language::Chinese, "adb_env_hint") => {
            "设置 FADB_ADB 可指定 adb 可执行文件路径；设置 FADB_FAKE=1 可启用确定性开发数据。"
        }
        (Language::Chinese, "coming_soon") => "后续里程碑开发",
        (Language::Chinese, "explicit_selection") => "为避免误操作，Fadb 不会自动选择设备。",
        (Language::Chinese, "loading") => "正在读取设备信息…",
        (Language::Chinese, "light") => "浅色",
        (Language::Chinese, "dark") => "深色",
        (Language::Chinese, "settings") => "设置",
        (Language::Chinese, "about") => "关于",
        (Language::Chinese, "settings.check_updates") => "检查更新",
        (Language::Chinese, "settings.auto_check_updates") => "自动检查",
        (Language::Chinese, "settings.auto_check_updates_hint") => {
            "启动 5 秒后及每小时检查一次更新。"
        }
        (Language::Chinese, "settings.auto_connect_terminal") => "打开终端时自动连接当前设备",
        (Language::Chinese, "settings.file_size_unit") => "文件大小单位",
        (Language::Chinese, "settings.screenshot_directory") => "截图保存目录",
        (Language::Chinese, "settings.screenshot_directory_hint") => {
            "留空时保存到程序当前目录下的 screenshots 文件夹；相对路径按程序当前目录解析。"
        }
        (Language::Chinese, "update.checking") => "正在检查更新…",
        (Language::Chinese, "update.up_to_date") => "已是最新版本",
        (Language::Chinese, "update.available") => "发现新版本",
        (Language::Chinese, "update.open_releases") => "查看发布页",
        (Language::Chinese, "update.check_failed") => "检查更新失败",
        (Language::Chinese, "update.check_failed_hint") => {
            "无法连接 GitHub 或 Gitee。请确认网络或系统代理可用，然后重试。"
        }
        (Language::Chinese, "update.download") => "下载并安装",
        (Language::Chinese, "update.cancel_download") => "取消下载",
        (Language::Chinese, "update.restart") => "重启并完成更新",
        (Language::Chinese, "update.download_failed") => "下载更新失败",
        (Language::Chinese, "update.download_failed_hint") => {
            "文件可能被杀毒软件拦截、网络或下载源异常，或目录需要管理员权限。可重试、把程序移到可写目录，或到发布页手动下载。"
        }
        (Language::Chinese, "update.cancelled") => "已取消更新下载",
        (Language::Chinese, "update.checksum_failed") => "更新文件校验失败",
        (Language::Chinese, "update.stage_failed") => "无法保存更新文件",
        (Language::Chinese, "close") => "关闭",
        (Language::Chinese, "fake") => "模拟设备",
        (Language::Chinese, "connect_android") => "连接 Android 设备",
        (Language::Chinese, "ip_host") => "IP / 主机",
        (Language::Chinese, "port") => "端口",
        (Language::Chinese, "connect") => "连接",
        (Language::Chinese, "disconnect") => "断开",
        (Language::Chinese, "connecting") => "正在连接",
        (Language::Chinese, "recent_network_devices") => "最近连接的网络设备",
        (Language::Chinese, "recent_endpoint_hint") => "未保留的端点退出后自动清除",
        (Language::Chinese, "endpoint_keep") => "保留",
        (Language::Chinese, "endpoint_unkeep") => "取消保留",
        (Language::Chinese, "endpoint_keep_hint") => {
            "保留后重启仍会显示，适合固定 IP 的长期调试设备"
        }
        (Language::Chinese, "forget") => "移除",
        (Language::Chinese, "connected_devices") => "已连接设备",
        (Language::Chinese, "devices_auto_refresh") => "列表每 3 秒自动刷新，断开即消失",
        (Language::Chinese, "selected") => "已选择",
        (Language::Chinese, "state_online") => "在线",
        (Language::Chinese, "state_offline") => "离线",
        (Language::Chinese, "state_unauthorized") => "未授权",
        (Language::Chinese, "state_unknown") => "未知",
        (Language::Chinese, "model") => "型号",
        (Language::Chinese, "serial") => "序列号",
        (Language::Chinese, "state") => "状态",
        (Language::Chinese, "product") => "产品",
        (Language::Chinese, "action") => "操作",
        (Language::Chinese, "select") => "选择",
        (Language::Chinese, "process_snapshot_hint") => "每 3 秒更新一次进程快照",
        (Language::Chinese, "applications_hint") => {
            "列出设备上已安装的应用；默认仅显示第三方应用。"
        }
        (Language::Chinese, "app_filter_third") => "第三方",
        (Language::Chinese, "app_filter_system") => "系统应用",
        (Language::Chinese, "app_filter_all") => "全部",
        (Language::Chinese, "apps_search_hint") => "搜索包名…",
        (Language::Chinese, "no_applications") => "没有读取到应用",
        (Language::Chinese, "app_badge_system") => "系统",
        (Language::Chinese, "app_badge_frozen") => "已冻结",
        (Language::Chinese, "app_details_hint") => "在左侧选择一个应用查看详情",
        (Language::Chinese, "app_info") => "应用信息",
        (Language::Chinese, "app_version") => "版本",
        (Language::Chinese, "app_target_sdk") => "目标 SDK",
        (Language::Chinese, "app_min_sdk") => "最低 SDK",
        (Language::Chinese, "app_installer") => "安装来源",
        (Language::Chinese, "app_first_install") => "首次安装",
        (Language::Chinese, "app_last_update") => "最近更新",
        (Language::Chinese, "app_apk_path") => "APK 路径",
        (Language::Chinese, "app_permissions") => "声明的权限",
        (Language::Chinese, "app_permissions_none") => "未声明权限",
        (Language::Chinese, "app_details_unavailable") => "未能读取应用信息",
        (Language::Chinese, "app_open") => "打开",
        (Language::Chinese, "app_force_stop") => "强制停止",
        (Language::Chinese, "app_clear_data") => "清除数据",
        (Language::Chinese, "app_freeze") => "冻结",
        (Language::Chinese, "app_unfreeze") => "解冻",
        (Language::Chinese, "app_uninstall") => "卸载",
        (Language::Chinese, "app_action_running") => "正在执行",
        (Language::Chinese, "app_confirm_clear_title") => "确认清除应用数据？",
        (Language::Chinese, "app_confirm_clear_body") => {
            "将清除该应用的所有数据（设置、账号、数据库），不可恢复。"
        }
        (Language::Chinese, "app_confirm_uninstall_title") => "确认卸载？",
        (Language::Chinese, "app_confirm_uninstall_body") => {
            "将从当前用户卸载该应用。系统应用仅移除当前用户的安装。"
        }
        (Language::Chinese, "confirm") => "确认",
        (Language::Chinese, "cancel") => "取消",
        (Language::Chinese, "performance_live_hint") => "持续采样，保留最近 60 秒",
        (Language::Chinese, "performance_waiting") => "正在采集性能数据…",
        (Language::Chinese, "no_processes") => "没有读取到进程",
        (Language::Chinese, "processes_search_hint") => "搜索进程名、PID 或用户",
        (Language::Chinese, "processes_no_match") => "没有匹配的进程",
        (Language::Chinese, "processes_sort_hint") => "点击按该列降序排序，再点一次恢复默认",
        (Language::Chinese, "pid") => "PID",
        (Language::Chinese, "process_name") => "进程",
        (Language::Chinese, "user") => "用户",
        (Language::Chinese, "cpu") => "CPU",
        (Language::Chinese, "memory") => "内存",
        (Language::Chinese, "resident") => "常驻内存",
        (Language::Chinese, "load_1m") => "1 分钟负载",
        (Language::Chinese, "battery") => "电量",
        (Language::Chinese, "performance_history") => "性能趋势",
        (Language::Chinese, "assistant_ready") => "已连接",
        (Language::Chinese, "assistant_not_configured") => "未配置",
        (Language::Chinese, "assistant_configure") => "配置…",
        (Language::Chinese, "assistant_privacy_note") => {
            "未配置提供商或未授权前，不会有任何数据离开本机。流式输出属于后续里程碑。"
        }
        (Language::Chinese, "assistant_empty_hint") => {
            "可以询问当前设备、ADB 报错或某行日志；未经授权，助手无法访问设备数据。"
        }
        (Language::Chinese, "assistant_you") => "你",
        (Language::Chinese, "assistant_label") => "助手",
        (Language::Chinese, "assistant_waiting") => "等待助手回复…",
        (Language::Chinese, "assistant_input_hint") => "向助手提问…",
        (Language::Chinese, "assistant_send") => "发送",
        (Language::Chinese, "assistant_send_hint") => "Enter 发送 · Shift+Enter 换行",
        (Language::Chinese, "assistant_attachment_lines") => "行",
        (Language::Chinese, "assistant_attachment_chars") => "字符",
        (Language::Chinese, "assistant_attachment_open") => "打开",
        (Language::Chinese, "assistant_long_input_hint") => "内容较长：发送时将自动保存为 txt 附件",
        (Language::Chinese, "ai_settings") => "AI 设置",
        (Language::Chinese, "ai_endpoint") => "接口地址（Base URL）",
        (Language::Chinese, "ai_model_name") => "模型名称",
        (Language::Chinese, "ai_api_key") => "API 密钥",
        (Language::Chinese, "ai_timeout_seconds") => "超时（秒）",
        (Language::Chinese, "ai_save") => "保存并连接",
        (Language::Chinese, "ai_disable") => "停用 AI",
        (Language::Chinese, "ai_settings_hint") => {
            "兼容 OpenAI 接口即可：OpenAI、DeepSeek、智谱 GLM、Ollama 等。密钥仅保存在本机。"
        }
        (Language::Chinese, "win_minimize") => "最小化",
        (Language::Chinese, "win_maximize") => "最大化",
        (Language::Chinese, "win_restore") => "还原",
        (Language::Chinese, "win_close") => "关闭",
        (Language::Chinese, "files_select_device") => "请先选择在线设备，再浏览设备文件。",
        (Language::Chinese, "files_back") => "后退",
        (Language::Chinese, "files_up") => "上一级",
        (Language::Chinese, "files_go") => "前往",
        (Language::Chinese, "files_new_folder") => "新建文件夹",
        (Language::Chinese, "files_upload") => "上传",
        (Language::Chinese, "files_upload_dialog") => "选择要上传的文件",
        (Language::Chinese, "files_upload_invalid_name") => "上传失败：本地文件名包含无效字符。",
        (Language::Chinese, "files_download") => "下载",
        (Language::Chinese, "files_download_dialog") => "选择保存位置",
        (Language::Chinese, "files_cancel_transfer") => "取消传输",
        (Language::Chinese, "files_loading") => "正在加载目录…",
        (Language::Chinese, "files_name") => "名称",
        (Language::Chinese, "files_permissions") => "权限",
        (Language::Chinese, "files_type") => "类型",
        (Language::Chinese, "files_size") => "大小",
        (Language::Chinese, "files_modified") => "修改时间",
        (Language::Chinese, "files_filter") => "过滤",
        (Language::Chinese, "files_empty") => "此文件夹为空",
        (Language::Chinese, "files_no_match") => "没有匹配的条目",
        (Language::Chinese, "files_kind_file") => "文件",
        (Language::Chinese, "files_kind_directory") => "文件夹",
        (Language::Chinese, "files_kind_symlink") => "符号链接",
        (Language::Chinese, "files_kind_other") => "其他",
        (Language::Chinese, "files_rename") => "重命名",
        (Language::Chinese, "files_delete") => "删除",
        (Language::Chinese, "files_transferring") => "正在传输…",
        (Language::Chinese, "files_transfer_uploading") => "正在上传",
        (Language::Chinese, "files_transfer_downloading") => "正在下载",
        (Language::Chinese, "files_overwrite_remote_title") => "覆盖远端文件？",
        (Language::Chinese, "files_overwrite_local_title") => "覆盖本地文件？",
        (Language::Chinese, "files_overwrite_body") => "「{}」已存在，是否替换？",
        (Language::Chinese, "files_replace") => "替换",
        (Language::Chinese, "files_delete_title") => "删除条目？",
        (Language::Chinese, "files_delete_body") => "将删除选中的条目，此操作不可恢复。",
        (Language::Chinese, "files_invalid_name") => "远端名称或所选条目无效。",
        (Language::Chinese, "files_enter") => "进入",
        (Language::Chinese, "files_copy_path") => "复制路径",
        (Language::Chinese, "screenshot_capture") => "截图",
        (Language::Chinese, "screenshot_retake") => "重新截图",
        (Language::Chinese, "screenshot_save_png") => "保存 PNG",
        (Language::Chinese, "screenshot_open_directory") => "打开截图目录",
        (Language::Chinese, "screenshot_fit") => "适应窗口",
        (Language::Chinese, "screenshot_actual") => "100%",
        (Language::Chinese, "screenshot_copy_image") => "复制图片",
        (Language::Chinese, "screenshot_capturing") => "正在截图并解码 PNG…",
        (Language::Chinese, "screenshot_hint") => "选择在线设备后，点击「截图」抓取当前屏幕。",
        (Language::Chinese, "screenshot_saved") => "已保存到 ",
        (Language::Chinese, "screenshot_pixels") => "像素",
        (Language::Chinese, "shell_title") => "交互式终端",
        (Language::Chinese, "shell_session") => "终端",
        (Language::Chinese, "shell_new_session") => "新建会话(Ctrl+Shift+T)",
        (Language::Chinese, "shell_close_session") => "关闭会话(Ctrl+Shift+W)",
        (Language::Chinese, "shell_status_disconnected") => "未连接",
        (Language::Chinese, "shell_status_connecting") => "连接中",
        (Language::Chinese, "shell_status_connected") => "已连接",
        (Language::Chinese, "shell_status_closing") => "断开中",
        (Language::Chinese, "shell_status_exited") => "已退出",
        (Language::Chinese, "shell_status_failed") => "连接失败",
        (Language::Chinese, "shell_hint") => {
            "专家接口 · Android PTY · 远端 stderr 通常与 stdout 合并 · 连接时按面板大小设定终端尺寸 · 滚轮或 Shift+PageUp 回溯历史"
        }
        (Language::Chinese, "shell_scroll_lines") => "行",
        (Language::Chinese, "shell_scroll_bottom") => "Shift+End 回到底部",
        (Language::Chinese, "shell_disconnect") => "断开",
        (Language::Chinese, "shell_clear_display") => "清屏",
        (Language::Chinese, "shell_copy_visible") => "复制可见内容",
        (Language::Chinese, "shell_copy_selection") => "复制所选",
        (Language::Chinese, "shell_paste") => "粘贴",
        (Language::Chinese, "shell_focus_terminal") => "聚焦终端",
        (Language::Chinese, "shell_select_online") => "请先选择在线设备再连接。",
        (Language::Chinese, "shell_empty_hint") => "点击「连接」并聚焦此终端后即可输入命令。",
        (Language::Chinese, "quick_commands_tag") => "快捷命令",
        (Language::Chinese, "quick_commands_more") => "更多快捷命令",
        (Language::Chinese, "quick_commands_manage") => "管理",
        (Language::Chinese, "quick_commands_manage_title") => "快捷命令管理",
        (Language::Chinese, "quick_commands_manage_hint") => {
            "记录常用命令,点击面板上的按钮即可发送;支持导入导出 JSON 文件。"
        }
        (Language::Chinese, "quick_commands_add") => "新增",
        (Language::Chinese, "quick_commands_delete") => "删除",
        (Language::Chinese, "quick_commands_label") => "名称",
        (Language::Chinese, "quick_commands_command") => "命令",
        (Language::Chinese, "quick_commands_run") => "执行",
        (Language::Chinese, "quick_commands_run_tip") => {
            "勾选后点击按钮会自动追加回车执行;取消勾选则仅输入命令,不执行。"
        }
        (Language::Chinese, "quick_commands_no_run_tip") => "仅输入,不自动执行",
        (Language::Chinese, "quick_commands_up") => "上移",
        (Language::Chinese, "quick_commands_down") => "下移",
        (Language::Chinese, "quick_commands_import") => "导入…",
        (Language::Chinese, "quick_commands_export") => "导出…",
        (Language::Chinese, "quick_commands_imported_prefix") => "已导入",
        (Language::Chinese, "quick_commands_imported_suffix") => "条快捷命令。",
        (Language::Chinese, "quick_commands_exported_prefix") => "已导出:",
        (Language::Chinese, "quick_commands_failed") => "操作失败",
        (Language::Chinese, "quick_commands_empty") => "暂无快捷命令,点击下方「新增」添加。",
        (Language::Chinese, "logcat_start") => "开始捕获",
        (Language::Chinese, "logcat_stop") => "停止",
        (Language::Chinese, "logcat_pause") => "暂停",
        (Language::Chinese, "logcat_resume") => "继续",
        (Language::Chinese, "logcat_clear") => "清空",
        (Language::Chinese, "logcat_save") => "保存日志",
        (Language::Chinese, "logcat_copy_visible") => "复制可见内容",
        (Language::Chinese, "logcat_copy_selection") => "复制所选",
        (Language::Chinese, "logcat_autoscroll") => "自动滚动",
        (Language::Chinese, "logcat_level") => "级别",
        (Language::Chinese, "logcat_level_all") => "全部",
        (Language::Chinese, "logcat_streaming") => "正在捕获日志",
        (Language::Chinese, "logcat_starting") => "正在连接 logcat…",
        (Language::Chinese, "logcat_idle") => "未在捕获",
        (Language::Chinese, "logcat_paused") => "已暂停（新日志被丢弃）",
        (Language::Chinese, "logcat_search_hint") => "搜索 TAG 或内容…",
        (Language::Chinese, "logcat_line_count") => "显示 {visible} / {total} 行",
        (Language::Chinese, "layout_loading") => "正在捕获视图层次…（忙碌界面可能需要数秒）",
        (Language::Chinese, "layout_empty") => "暂无快照，点击「刷新」捕获当前界面。",
        (Language::Chinese, "layout_export") => "导出 XML",
        (Language::Chinese, "layout_search_hint") => "搜索 class / id / 文本…",
        (Language::Chinese, "layout_node_count") => "节点数",
        (Language::Chinese, "layout_attributes") => "属性",
        (Language::Chinese, "layout_no_selection") => "在左侧选择一个节点查看属性。",
        (Language::Chinese, "layout_copy_hint") => "复制该子树的文本摘要",
        (Language::Chinese, "attr_class") => "类名",
        (Language::Chinese, "attr_resource_id") => "资源 ID",
        (Language::Chinese, "attr_text") => "文本",
        (Language::Chinese, "attr_content_desc") => "内容描述",
        (Language::Chinese, "attr_package") => "包名",
        (Language::Chinese, "attr_bounds") => "边界 (x, y, 宽, 高)",
        (Language::Chinese, "attr_children") => "子节点",
        (Language::Chinese, "attr_clickable") => "可点击",
        (Language::Chinese, "attr_scrollable") => "可滚动",
        (Language::Chinese, "attr_enabled") => "可用",
        (Language::Chinese, "attr_selected") => "选中",
        (Language::Chinese, "attr_focused") => "聚焦",
        (Language::Chinese, "attr_yes") => "是",
        (Language::Chinese, "attr_no") => "否",
        (Language::Chinese, "attr_disabled") => "已禁用",
        (Language::Chinese, "copy") => "复制",
        (Language::Chinese, "webview_refresh_sockets") => "刷新调试服务",
        (Language::Chinese, "webview_sockets") => "调试服务（DevTools socket）",
        (Language::Chinese, "webview_pages") => "可调试页面",
        (Language::Chinese, "webview_none_found") => {
            "未发现 WebView 调试服务。应用需开启 setWebContentsDebuggingEnabled(true)，且存在运行中的 WebView/浏览器进程。"
        }
        (Language::Chinese, "webview_select_socket") => "选择一个调试服务查看页面。",
        (Language::Chinese, "webview_no_pages") => "该调试服务没有可调试页面。",
        (Language::Chinese, "webview_col_title") => "标题",
        (Language::Chinese, "webview_col_url") => "URL",
        (Language::Chinese, "webview_col_type") => "类型",
        (Language::Chinese, "webview_col_action") => "操作",
        (Language::Chinese, "webview_open_page") => "打开页面",
        (Language::Chinese, "webview_open_devtools") => "打开调试器",
        (Language::Chinese, "webview_copy_url") => "复制调试地址",
        (Language::Chinese, "webview_debug_hint") => {
            "调试器通过本地端口转发（DevTools 协议）在浏览器中打开；转发会在刷新服务列表时自动清理。"
        }
        (Language::Chinese, "applications_install") => "安装 APK…",
        (Language::Chinese, "applications_install_running") => "正在安装 APK…",
        (Language::Chinese, "applications_install_ok") => "APK 安装成功",
        (Language::Chinese, "applications_drop_install") => "释放以安装 APK",
        (Language::Chinese, "applications.install_no_reason") => "APK 安装失败",
        (Language::Chinese, "applications.drop_needs_device") => "请先选择设备，再安装 APK",
        (Language::Chinese, "wireless") => "无线调试",
        (Language::Chinese, "wireless_hint") => "支持配对、切换无线模式与发现局域网调试服务。",
        (Language::Chinese, "wireless_pair") => "配对地址",
        (Language::Chinese, "wireless_pair_go") => "配对",
        (Language::Chinese, "wireless_pairing") => "正在配对…",
        (Language::Chinese, "wireless_pair_ok") => "配对成功，请用设备 IP 连接。",
        (Language::Chinese, "wireless_code") => "配对码",
        (Language::Chinese, "wireless_tcpip") => "无线模式",
        (Language::Chinese, "wireless_tcpip_running") => "正在切换到无线模式…",
        (Language::Chinese, "wireless_tcpip_ok") => "已切换到无线模式，请用设备 IP 连接。",
        (Language::Chinese, "wireless_tcpip_hint") => {
            "将当前设备切换到网络调试（端口 5555），随后用设备 IP 连接。"
        }
        (Language::Chinese, "wireless_tcpip_need_device") => "请先选择一个设备",
        (Language::Chinese, "wireless_mdns") => "发现设备",
        (Language::Chinese, "wireless_mdns_hint") => "列出局域网内正在广播的调试服务。",
        (Language::Chinese, "wireless_connect") => "连接",
        (Language::Chinese, "wireless_none") => "未发现调试服务。",
        (Language::Chinese, "mirror") => "投屏",
        (Language::Chinese, "mirror_hint") => {
            "将所选设备的实时画面镜像到本窗口（仅视频，不注入触控）。"
        }
        (Language::Chinese, "mirror_start") => "开始投屏",
        (Language::Chinese, "mirror_stop") => "停止投屏",
        (Language::Chinese, "mirror_starting") => "正在启动设备端服务…",
        (Language::Chinese, "mirror_running") => "投屏中",
        (Language::Chinese, "mirror_native") => "原生分辨率",
        (Language::Chinese, "mirror_need_device") => "请先选择一个在线设备",
        (Language::Chinese, "mirror_waiting") => "等待设备视频流…",
        (Language::Chinese, "mirror_remote") => "遥控器",
        (Language::Chinese, "mirror_key_power") => "电源",
        (Language::Chinese, "mirror_key_mute") => "静音",
        (Language::Chinese, "mirror_key_play") => "播放",
        (Language::Chinese, "mirror_key_vol_up") => "音量+",
        (Language::Chinese, "mirror_key_vol_down") => "音量-",
        (Language::Chinese, "mirror_key_menu") => "菜单",
        (Language::Chinese, "mirror_key_home") => "主页",
        (Language::Chinese, "mirror_key_back") => "返回",
        (Language::Chinese, "mirror_record") => "录像",
        (Language::Chinese, "mirror_record_stop") => "停止录像",
        (Language::Chinese, "mirror_recording") => "录像中",
        (Language::Chinese, "mirror_record_saved") => "录像已保存",
        (Language::Chinese, "mirror_need_mirror") => "请先开始投屏",
        (Language::Chinese, "mirror_record_frames") => "帧",
        (Language::Chinese, "mirror.jar_write_failed") => "写入投屏服务临时文件失败",
        (Language::Chinese, "mirror.push_failed") => "推送投屏服务到设备失败",
        (Language::Chinese, "mirror.listen_failed") => "本机监听端口失败",
        (Language::Chinese, "mirror.forward_failed") => "建立 ADB 端口转发失败",
        (Language::Chinese, "mirror.shell_failed") => "启动设备端进程失败",
        (Language::Chinese, "mirror.server_start_timeout") => "设备端服务启动超时",
        (Language::Chinese, "mirror.stream_failed") => "视频流异常",
        (Language::Chinese, "mirror.codec_mismatch") => "视频流编码不是 H.264",
        (Language::Chinese, "mirror.record_empty") => "录像未捕获到画面",
        (Language::Chinese, "mirror.record_not_running") => "当前没有投屏会话",
        (Language::Chinese, "mirror.record_write_failed") => "写入录像文件失败",
        (Language::Chinese, "adb.cancelled") => "操作已取消",
        (Language::Chinese, "adb.command_failed") => "ADB 命令执行失败",
        (Language::Chinese, "adb.devices.invalid_line") => "ADB 设备列表格式异常",
        (Language::Chinese, "adb.not_found") => "未找到 adb 可执行文件",
        (Language::Chinese, "adb.output_limit") => "输出超过大小限制",
        (Language::Chinese, "adb.read_failed") => "读取 adb 输出失败",
        (Language::Chinese, "adb.spawn_failed") => "无法启动 adb 进程",
        (Language::Chinese, "adb.stderr_missing") => "无法获取 adb 标准错误流",
        (Language::Chinese, "adb.stdout_missing") => "无法获取 adb 标准输出流",
        (Language::Chinese, "adb.timed_out") => "ADB 命令执行超时",
        (Language::Chinese, "adb.wait_failed") => "等待 adb 进程退出失败",
        (Language::Chinese, "device.generation_changed") => "设备已重新连接，请刷新",
        (Language::Chinese, "device.not_found") => "设备不存在或已断开",
        (Language::Chinese, "device.unavailable") => "设备当前不可用",
        (Language::Chinese, "file.create_directory_failed") => "创建文件夹失败",
        (Language::Chinese, "file.delete_failed") => "删除失败",
        (Language::Chinese, "file.delete_invalid") => "删除目标无效",
        (Language::Chinese, "file.delete_not_regular_file") => "只能删除常规文件或文件夹",
        (Language::Chinese, "file.download_failed") => "下载失败",
        (Language::Chinese, "file.exists_probe_failed") => "无法确认设备上的目标文件是否存在",
        (Language::Chinese, "file.list_failed") => "读取目录失败",
        (Language::Chinese, "file.list_invalid_record") => "目录列表包含异常条目",
        (Language::Chinese, "file.list_no_output") => "设备没有返回目录内容",
        (Language::Chinese, "file.list_not_directory") => "目录不存在或不是文件夹",
        (Language::Chinese, "file.list_unreadable") => "没有权限读取该目录",
        (Language::Chinese, "file.list_unsupported_shell") => {
            "设备缺少可用的目录读取命令（无法调用 printf）"
        }
        (Language::Chinese, "file.local_exists") => "本地文件已存在",
        (Language::Chinese, "file.local_source_missing") => "本地文件不存在",
        (Language::Chinese, "file.local_source_not_file") => "本地路径不是常规文件",
        (Language::Chinese, "file.local_symlink_refused") => "出于安全考虑已拒绝符号链接",
        (Language::Chinese, "file.path.component_invalid") => "路径包含非法字符",
        (Language::Chinese, "file.path.escapes_root") => "路径越出了允许的根目录",
        (Language::Chinese, "file.path.invalid") => "路径无效",
        (Language::Chinese, "file.remote_exists") => "远端文件已存在",
        (Language::Chinese, "file.rename_failed") => "重命名失败",
        (Language::Chinese, "file.rename_invalid") => "重命名目标无效",
        (Language::Chinese, "file.upload_failed") => "上传失败",
        (Language::Chinese, "screenshot.capture_failed") => "截图失败",
        (Language::Chinese, "screenshot.dimensions.invalid") => "截图尺寸无效",
        (Language::Chinese, "screenshot.invalid_png") => "截图不是有效的 PNG",
        (Language::Chinese, "screenshot.save_failed") => "保存截图失败",
        (Language::Chinese, "screenshot.open_directory_failed") => "打开截图目录失败",
        (Language::Chinese, "shell.already_closed") => "终端会话已关闭",
        (Language::Chinese, "shell.close_timed_out") => "关闭终端会话超时",
        (Language::Chinese, "shell.input.empty") => "输入为空",
        (Language::Chinese, "shell.input.too_large") => "输入超过大小限制",
        (Language::Chinese, "shell.kill_failed") => "终止终端进程失败",
        (Language::Chinese, "shell.pipe_missing") => "终端管道缺失",
        (Language::Chinese, "shell.read_failed") => "读取终端输出失败",
        (Language::Chinese, "shell.size.invalid") => "终端尺寸无效",
        (Language::Chinese, "shell.spawn_failed") => "无法启动终端会话",
        (Language::Chinese, "shell.wait_failed") => "等待终端进程退出失败",
        (Language::Chinese, "shell.write_failed") => "向终端写入失败",
        (Language::Chinese, "shell.session_not_found") => "终端会话不存在或已关闭",
        (Language::Chinese, "shell.input_queue_full") => "终端输入过于频繁，请稍后重试",
        (Language::Chinese, "runtime.shell_registry_unavailable") => "终端输入通道暂不可用",
        (Language::Chinese, "runtime.command_queue_full") => "操作过于频繁，请稍后重试",
        (Language::Chinese, "runtime.task_failed") => "后台任务执行失败",
        (Language::Chinese, "adb.devices.refresh_failed") => "刷新设备列表失败",
        (Language::Chinese, "adb.endpoint.invalid") => "ADB 连接地址无效",
        (Language::Chinese, "adb.endpoint.port_invalid") => "ADB 端口无效",
        (Language::Chinese, "device.serial.invalid") => "设备序列号无效",
        (Language::Chinese, "application.package.invalid") => "应用包名无效",
        (Language::Chinese, "ai.not_configured") => "尚未配置 AI 服务商",
        (Language::Chinese, "ai.request_failed") => "AI 请求失败",
        (Language::Chinese, "ai.settings_invalid") => "请填写 AI 服务地址和模型名称",
        (Language::Chinese, "file.name_not_utf8") => "文件名不是有效的 UTF-8 文本",
        (Language::Chinese, "file.delete_confirmation_required") => "删除前需要先确认",
        (Language::Chinese, "file.rename_destination_missing") => "请填写重命名后的名称",
        (Language::Chinese, "files.list_timeout") => "读取目录超时",
        (Language::Chinese, "screenshot.decode_failed") => "截图解码失败",
        (Language::Chinese, "screenshot.decode_task_failed") => "截图解码任务失败",
        (Language::Chinese, "screenshot.dimensions_too_large") => "截图尺寸超出上限",
        (Language::Chinese, "screenshot.rgba.invalid") => "截图像素数据无效",
        (Language::Chinese, "shell.input_routing_failed") => "终端输入未能送达会话",
        (Language::Chinese, "layout.dump_failed") => "捕获视图层次失败",
        (Language::Chinese, "layout.parse_failed") => "解析视图层次失败",
        (Language::Chinese, "logcat.spawn_failed") => "无法启动日志会话",
        (Language::Chinese, "logcat.wait_failed") => "等待日志进程退出失败",
        (Language::Chinese, "webview.forward_failed") => "建立端口转发失败",
        (Language::Chinese, "webview.pages_unreachable") => "无法访问 DevTools 调试接口",
        (Language::Chinese, "applications.install_failed") => "APK 安装失败",
        (Language::Chinese, "adb.pair_failed") => "无线配对失败",
        (Language::Chinese, "adb.tcpip_failed") => "切换无线模式失败",
        (Language::Chinese, "adb.mdns_failed") => "发现调试服务失败",
        (Language::Chinese, "wireless.pair_invalid") => {
            "配对信息无效：请检查地址、端口与配对码（6–8 位数字）"
        }
        (Language::Chinese, "device.target_stale") => "设备已不在线，请刷新后重试",
        (Language::Chinese, "settings.category.general") => "通用",
        (Language::Chinese, "settings.category.device_adb") => "设备与 ADB",
        (Language::Chinese, "settings.category.terminal") => "终端",
        (Language::Chinese, "settings.category.files") => "文件管理",
        (Language::Chinese, "settings.category.screenshots") => "截图",
        (Language::Chinese, "settings.category.ai") => "AI 助手",
        (Language::Chinese, "settings.category.about") => "关于",
        (Language::Chinese, "settings.category.general.description") => {
            "个性化您的使用体验，让调试更高效"
        }
        (Language::Chinese, "settings.category.device_adb.description") => {
            "查看 ADB 环境与设备连接信息"
        }
        (Language::Chinese, "settings.category.terminal.description") => "终端打开时的连接行为",
        (Language::Chinese, "settings.category.files.description") => "文件列表的显示方式",
        (Language::Chinese, "settings.category.screenshots.description") => {
            "截图保存位置与目录管理"
        }
        (Language::Chinese, "settings.category.ai.description") => {
            "配置 AI 服务提供商、模型与访问密钥"
        }
        (Language::Chinese, "settings.category.about.description") => {
            "版本信息、更新日志、项目链接与许可证"
        }
        (Language::Chinese, "settings.changelog.title") => "更新日志",
        (Language::Chinese, "settings.changelog.description") => "点击版本展开查看新增、变更与修复",
        (Language::Chinese, "settings.changelog.released") => "发布于",
        (Language::Chinese, "settings.changelog.unreleased") => "未发布",
        (Language::Chinese, "settings.changelog.added") => "新增",
        (Language::Chinese, "settings.changelog.changed") => "变更",
        (Language::Chinese, "settings.changelog.fixed") => "修复",
        (Language::Chinese, "settings.changelog.removed") => "移除",
        (Language::Chinese, "settings.changelog.english_note") => "更新日志原文为简体中文。",
        (Language::Chinese, "settings.changelog.load_more") => "加载更多",
        (Language::Chinese, "settings.changelog.view_github") => "在 GitHub 查看",
        (Language::Chinese, "settings.changelog.view_gitee") => "在 Gitee 查看",
        (Language::Chinese, "settings.navigation.tagline") => "Android 设备调试工具箱",
        (Language::Chinese, "settings.navigation.check_updates") => "检查更新",
        (Language::Chinese, "switch_to_light") => "切换到浅色主题",
        (Language::Chinese, "switch_to_dark") => "切换到深色主题",
        (Language::Chinese, "settings.section.adb") => "ADB",
        (Language::Chinese, "settings.section.appearance") => "外观设置",
        (Language::Chinese, "settings.section.startup") => "启动行为",
        (Language::Chinese, "settings.section.update") => "更新",
        (Language::Chinese, "settings.section.files") => "文件显示",
        (Language::Chinese, "settings.section.screenshots") => "截图保存",
        (Language::Chinese, "settings.section.screenshot_capture") => "截图与连续截图",
        (Language::Chinese, "settings.section.terminal") => "终端",
        (Language::Chinese, "settings.section.quick_commands") => "快捷命令",
        (Language::Chinese, "settings.section.ai_provider") => "AI 服务提供商",
        (Language::Chinese, "settings.section.ai_privacy") => "数据与隐私",
        (Language::Chinese, "settings.section.about") => "关于 Fadb",
        (Language::Chinese, "settings.ai.provider") => "服务提供商",
        (Language::Chinese, "settings.ai.provider.openai") => "OpenAI",
        (Language::Chinese, "settings.ai.provider.deepseek") => "DeepSeek",
        (Language::Chinese, "settings.ai.provider.zhipu") => "智谱 GLM",
        (Language::Chinese, "settings.ai.provider.ollama") => "Ollama",
        (Language::Chinese, "settings.ai.provider.custom") => "自定义",
        (Language::Chinese, "settings.ai.saved") => "已应用 AI 设置，正在连接…",
        (Language::Chinese, "settings.ai.disabled") => "已停用 AI 服务",
        (Language::Chinese, "settings.current_version") => "当前版本",
        (Language::Chinese, "settings.check_now") => "立即检查",
        (Language::Chinese, "settings.update.idle") => "尚未检查更新",
        (Language::Chinese, "settings.auto_connect_terminal_hint") => {
            "切换到终端面板时，自动连接当前选中的在线设备"
        }
        (Language::Chinese, "settings.screenshot.browse") => "浏览…",
        (Language::Chinese, "settings.screenshot.apply") => "应用",
        (Language::Chinese, "settings.screenshot.applied") => "已应用新的截图目录",
        (Language::Chinese, "settings.screenshot.invalid") => "无法使用该目录：",
        (Language::Chinese, "settings.screenshot.auto_capture") => "打开截图面板时自动截图",
        (Language::Chinese, "settings.screenshot.auto_capture_hint") => {
            "进入截图模块时立即抓取一张当前屏幕"
        }
        (Language::Chinese, "settings.screenshot.enabled") => "启用",
        (Language::Chinese, "settings.screenshot.continuous_count") => "连续截图张数",
        (Language::Chinese, "settings.screenshot.continuous_count_hint") => {
            "一次连续截图的总张数（最多 1000 张）"
        }
        (Language::Chinese, "settings.screenshot.continuous_interval") => "截图间隔",
        (Language::Chinese, "settings.screenshot.continuous_interval_hint") => {
            "相邻两张截图之间的时间间隔"
        }
        (Language::Chinese, "settings.screenshot.count_unit") => "张",
        (Language::Chinese, "settings.screenshot.interval_unit") => "秒",
        (Language::Chinese, "settings.screenshot.limits_applied") => "已应用连续截图设置",
        (Language::Chinese, "settings.screenshot.invalid_count") => "张数需为 1 到 1000 之间的整数",
        (Language::Chinese, "settings.screenshot.invalid_interval") => {
            "间隔需为 1 到 3600 秒之间的整数"
        }
        (Language::Chinese, "settings.screenshot.confirm_high_count") => {
            "张数超过 100 张，连续截图可能占用较多磁盘空间，确认继续？"
        }
        (Language::Chinese, "settings.screenshot.count_label") => "张数",
        (Language::Chinese, "settings.screenshot.interval_label") => "间隔",
        (Language::Chinese, "settings.screenshot.confirm_high_count_action") => "确认并应用",
        (Language::Chinese, "settings.screenshot.limits_hint") => "可设置张数范围",
        (Language::Chinese, "screenshot_continuous_start") => "连续截图",
        (Language::Chinese, "screenshot_continuous_start_hint") => "按当前设置的张数与间隔连续截图",
        (Language::Chinese, "screenshot_continuous_stop") => "停止连续截图",
        (Language::Chinese, "screenshot_continuous_progress") => "连续截图中",
        (Language::Chinese, "screenshot_continuous_completed") => "连续截图完成，已保存",
        (Language::Chinese, "screenshot_continuous_stopped") => "连续截图已停止，已保存",
        (Language::Chinese, "screenshot_continuous_device_lost") => {
            "设备已断开或切换，连续截图已停止，已保存"
        }
        (Language::Chinese, "screenshot_continuous_low_disk") => {
            "磁盘剩余空间不足，连续截图已停止，已保存"
        }
        (Language::Chinese, "screenshot.low_disk_space") => "磁盘剩余空间不足，无法保存截图",
        (Language::Chinese, "settings.back_to_app") => "返回应用",
        (Language::Chinese, "settings.about.links") => "项目链接",
        (Language::Chinese, "settings.about.license") => "开源许可证",
        (Language::Chinese, "settings.footer.hint") => "设置修改后自动保存",
        (Language::Chinese, "settings.reset") => "恢复默认设置",
        (Language::Chinese, "settings.reset_confirm") => "恢复当前分类的默认设置？",
        (Language::Chinese, "settings.reset_confirm_action") => "确认恢复",
        (_, "overview") => "Overview",
        (_, "navigation_collapse") => "Collapse navigation",
        (_, "navigation_expand") => "Expand navigation",
        (_, "overview_na") => "N/A",
        (_, "overview_copy_hint") => "Click to copy",
        (_, "copied") => "Copied",
        (_, "overview_not_loaded") => {
            "Overview data is not loaded yet. Press Refresh in the top bar."
        }
        (_, "overview_unauthorized") => "Authorize USB debugging on the device, then refresh.",
        (_, "overview_offline") => "The device is offline. Reconnect it or restart ADB.",
        (_, "overview_unknown_state") => "The device is in an unsupported ADB state.",
        (_, "overview_cpu_cores") => "cores",
        (_, "overview_field_name") => "Name",
        (_, "overview_field_brand") => "Brand",
        (_, "overview_field_model") => "Model",
        (_, "overview_field_serial") => "Serial",
        (_, "overview_field_android") => "Android version",
        (_, "overview_field_kernel") => "Kernel",
        (_, "overview_field_cpu") => "Processor",
        (_, "overview_field_memory") => "Memory",
        (_, "overview_field_storage") => "Storage",
        (_, "overview_field_battery") => "Battery",
        (_, "overview_field_physical") => "Physical resolution",
        (_, "overview_field_resolution") => "Resolution",
        (_, "overview_field_font") => "Font scale",
        (_, "overview_field_wifi") => "Wi-Fi",
        (_, "overview_field_ip") => "IP address",
        (_, "overview_field_mac") => "MAC address",
        (_, "files") => "Files",
        (_, "applications") => "Applications",
        (_, "processes") => "Processes",
        (_, "performance") => "Performance",
        (_, "shell") => "Shell",
        (_, "layout") => "Layout",
        (_, "screenshot") => "Screenshot",
        (_, "logcat") => "Logcat",
        (_, "webview") => "WebView",
        (Language::Chinese, "assistant") => "AI 助手",
        (_, "assistant") => "AI Assistant",
        (_, "select_device") => "Select a device",
        (_, "no_device") => "No connected devices",
        (_, "refresh") => "Refresh",
        (_, "stop") => "Stop",
        (_, "start") => "Start",
        (_, "device_manager") => "Device Manager",
        (_, "diagnostics") => "ADB Info",
        (_, "appearance") => "Appearance",
        (_, "theme") => "Theme",
        (_, "language") => "Language",
        (_, "open") => "Open",
        (_, "details") => "Details",
        (_, "hide") => "Hide",
        (_, "adb_executable") => "ADB executable",
        (_, "adb.not_found") => "ADB was not found",
        (_, "adb.fadb_adb_invalid") => "The FADB_ADB environment variable points to a missing file",
        (_, "adb_download") => "Official download",
        (_, "adb_download_link") => "developer.android.com",
        (_, "version") => "Version",
        (_, "detected_devices") => "Detected devices",
        (_, "unknown") => "Unknown",
        (_, "adb_not_available") => "Not available; fake fallback may be active",
        (_, "adb_env_hint") => {
            "Set FADB_ADB to choose an explicit adb executable. Set FADB_FAKE=1 for deterministic development data."
        }
        (_, "coming_soon") => "Planned for a later milestone",
        (_, "explicit_selection") => {
            "Fadb never selects a device automatically, preventing accidental operations."
        }
        (_, "loading") => "Loading device information…",
        (_, "light") => "Light",
        (_, "dark") => "Dark",
        (_, "settings") => "Settings",
        (_, "about") => "About",
        (_, "settings.check_updates") => "Check for updates",
        (_, "settings.auto_check_updates") => "Automatic update checks",
        (_, "settings.auto_check_updates_hint") => {
            "Check for updates 5 seconds after launch and then every hour."
        }
        (_, "settings.auto_connect_terminal") => {
            "Connect the current device when the terminal opens"
        }
        (_, "settings.file_size_unit") => "File size unit",
        (_, "settings.screenshot_directory") => "Screenshot folder",
        (_, "settings.screenshot_directory_hint") => {
            "Leave empty to save in the screenshots folder under the working directory; relative paths resolve against it."
        }
        (_, "update.checking") => "Checking for updates…",
        (_, "update.up_to_date") => "Fadb is up to date",
        (_, "update.available") => "New version available",
        (_, "update.open_releases") => "Open release page",
        (_, "update.check_failed") => "Update check failed",
        (_, "update.check_failed_hint") => {
            "Could not reach GitHub or Gitee. Check your network or system proxy, then retry."
        }
        (_, "update.download") => "Download and install",
        (_, "update.cancel_download") => "Cancel download",
        (_, "update.restart") => "Restart to finish updating",
        (_, "update.download_failed") => "Update download failed",
        (_, "update.download_failed_hint") => {
            "The file may have been blocked, a download source may be unavailable, or the folder \
             may need admin rights. Retry, move the app to a writable folder, or download \
             manually from the release page."
        }
        (_, "update.cancelled") => "Update download cancelled",
        (_, "update.checksum_failed") => "Update file verification failed",
        (_, "update.stage_failed") => "Could not save the update file",
        (_, "close") => "Close",
        (_, "fake") => "Fake device",
        (_, "connect_android") => "Connect an Android device",
        (_, "ip_host") => "IP / host",
        (_, "port") => "Port",
        (_, "connect") => "Connect",
        (_, "disconnect") => "Disconnect",
        (_, "connecting") => "Connecting",
        (_, "recent_network_devices") => "Recent network devices",
        (_, "recent_endpoint_hint") => "Unpinned endpoints are forgotten when the app exits",
        (_, "endpoint_keep") => "Keep",
        (_, "endpoint_unkeep") => "Unpin",
        (_, "endpoint_keep_hint") => {
            "Kept endpoints survive a restart; useful for fixed-IP debug devices"
        }
        (_, "forget") => "Forget",
        (_, "connected_devices") => "Connected devices",
        (_, "devices_auto_refresh") => "Refreshes every 3 seconds; disconnected devices disappear",
        (_, "selected") => "Selected",
        (_, "state_online") => "Online",
        (_, "state_offline") => "Offline",
        (_, "state_unauthorized") => "Unauthorized",
        (_, "state_unknown") => "Unknown",
        (_, "model") => "Model",
        (_, "serial") => "Serial",
        (_, "state") => "State",
        (_, "product") => "Product",
        (_, "action") => "Action",
        (_, "select") => "Select",
        (_, "process_snapshot_hint") => "Refreshes every 3 seconds",
        (_, "applications_hint") => {
            "Lists the apps installed on the device; third-party only by default."
        }
        (_, "app_filter_third") => "Third-party",
        (_, "app_filter_system") => "System apps",
        (_, "app_filter_all") => "All",
        (_, "apps_search_hint") => "Search packages…",
        (_, "no_applications") => "No applications returned",
        (_, "app_badge_system") => "System",
        (_, "app_badge_frozen") => "Frozen",
        (_, "app_details_hint") => "Select an app on the left to see its details",
        (_, "app_info") => "App info",
        (_, "app_version") => "Version",
        (_, "app_target_sdk") => "Target SDK",
        (_, "app_min_sdk") => "Min SDK",
        (_, "app_installer") => "Installer",
        (_, "app_first_install") => "First installed",
        (_, "app_last_update") => "Last updated",
        (_, "app_apk_path") => "APK path",
        (_, "app_permissions") => "Requested permissions",
        (_, "app_permissions_none") => "No requested permissions",
        (_, "app_details_unavailable") => "Could not read the app details",
        (_, "app_open") => "Open",
        (_, "app_force_stop") => "Force stop",
        (_, "app_clear_data") => "Clear data",
        (_, "app_freeze") => "Freeze",
        (_, "app_unfreeze") => "Unfreeze",
        (_, "app_uninstall") => "Uninstall",
        (_, "app_action_running") => "Running",
        (_, "app_confirm_clear_title") => "Clear app data?",
        (_, "app_confirm_clear_body") => {
            "All data of this app (settings, accounts, databases) will be erased. This cannot \
be undone."
        }
        (_, "app_confirm_uninstall_title") => "Uninstall?",
        (_, "app_confirm_uninstall_body") => {
            "The app will be uninstalled for the current user. For system apps this removes it \
only for the current user."
        }
        (_, "confirm") => "Confirm",
        (_, "cancel") => "Cancel",
        (_, "files_select_device") => "Select an online device to browse its files.",
        (_, "files_back") => "Back",
        (_, "files_up") => "Up",
        (_, "files_go") => "Go",
        (_, "files_new_folder") => "New folder",
        (_, "files_upload") => "Upload",
        (_, "files_upload_dialog") => "Choose a file to upload",
        (_, "files_upload_invalid_name") => {
            "Upload failed: the local file name contains invalid characters."
        }
        (_, "files_download") => "Download",
        (_, "files_download_dialog") => "Save the downloaded file",
        (_, "files_cancel_transfer") => "Cancel transfer",
        (_, "files_loading") => "Loading directory…",
        (_, "files_name") => "Name",
        (_, "files_permissions") => "Permissions",
        (_, "files_type") => "Type",
        (_, "files_size") => "Size",
        (_, "files_modified") => "Modified",
        (_, "files_filter") => "Filter",
        (_, "files_empty") => "This folder is empty",
        (_, "files_no_match") => "No matching entries",
        (_, "files_kind_file") => "File",
        (_, "files_kind_directory") => "Folder",
        (_, "files_kind_symlink") => "Symlink",
        (_, "files_kind_other") => "Other",
        (_, "files_rename") => "Rename",
        (_, "files_delete") => "Delete",
        (_, "files_transferring") => "Transferring…",
        (_, "files_transfer_uploading") => "Uploading",
        (_, "files_transfer_downloading") => "Downloading",
        (_, "files_overwrite_remote_title") => "Overwrite remote file?",
        (_, "files_overwrite_local_title") => "Overwrite local file?",
        (_, "files_overwrite_body") => "\"{}\" already exists. Replace it?",
        (_, "files_replace") => "Replace",
        (_, "files_delete_title") => "Delete entry?",
        (_, "files_delete_body") => "The selected entry will be deleted. This cannot be undone.",
        (_, "files_invalid_name") => "The remote name or selection is invalid.",
        (_, "files_enter") => "Enter",
        (_, "files_copy_path") => "Copy path",
        (_, "screenshot_capture") => "Capture",
        (_, "screenshot_retake") => "Retake",
        (_, "screenshot_save_png") => "Save PNG",
        (_, "screenshot_open_directory") => "Open screenshot folder",
        (_, "screenshot_fit") => "Fit",
        (_, "screenshot_actual") => "100%",
        (_, "screenshot_copy_image") => "Copy image",
        (_, "screenshot.open_directory_failed") => "Failed to open the screenshot directory",
        (_, "screenshot_capturing") => "Capturing and decoding PNG…",
        (_, "screenshot_hint") => "Select an online device, then capture its current screen.",
        (_, "screenshot_saved") => "Saved to ",
        (_, "screenshot_pixels") => "pixels",
        (_, "shell_title") => "Interactive Shell",
        (_, "shell_session") => "Terminal",
        (_, "shell_new_session") => "New session (Ctrl+Shift+T)",
        (_, "shell_close_session") => "Close session (Ctrl+Shift+W)",
        (_, "shell_status_disconnected") => "Disconnected",
        (_, "shell_status_connecting") => "Connecting",
        (_, "shell_status_connected") => "Connected",
        (_, "shell_status_closing") => "Closing",
        (_, "shell_status_exited") => "Exited",
        (_, "shell_status_failed") => "Failed",
        (_, "shell_hint") => {
            "Expert interface - Android PTY - remote stderr usually merged - panel size set on \
             connect - wheel or Shift+PageUp to scroll history"
        }
        (_, "shell_scroll_lines") => "lines",
        (_, "shell_scroll_bottom") => "Shift+End to bottom",
        (_, "shell_disconnect") => "Disconnect",
        (_, "shell_clear_display") => "Clear display",
        (_, "shell_copy_visible") => "Copy visible",
        (_, "shell_copy_selection") => "Copy selection",
        (_, "shell_paste") => "Paste",
        (_, "shell_focus_terminal") => "Focus terminal",
        (_, "shell_select_online") => "Select an online device before connecting.",
        (_, "shell_empty_hint") => "Click Connect, then focus this terminal to type.",
        (_, "quick_commands_tag") => "Quick commands",
        (_, "quick_commands_more") => "More quick commands",
        (_, "quick_commands_manage") => "Manage",
        (_, "quick_commands_manage_title") => "Manage Quick Commands",
        (_, "quick_commands_manage_hint") => {
            "Save frequently used commands and send them with one click on the bar; import/export as JSON."
        }
        (_, "quick_commands_add") => "Add",
        (_, "quick_commands_delete") => "Delete",
        (_, "quick_commands_label") => "Name",
        (_, "quick_commands_command") => "Command",
        (_, "quick_commands_run") => "Run",
        (_, "quick_commands_run_tip") => {
            "When checked, clicking the button appends Enter and runs the command; otherwise it only types it."
        }
        (_, "quick_commands_no_run_tip") => "Types the command without running it",
        (_, "quick_commands_up") => "Up",
        (_, "quick_commands_down") => "Down",
        (_, "quick_commands_import") => "Import…",
        (_, "quick_commands_export") => "Export…",
        (_, "quick_commands_imported_prefix") => "Imported",
        (_, "quick_commands_imported_suffix") => "quick command(s).",
        (_, "quick_commands_exported_prefix") => "Exported to:",
        (_, "quick_commands_failed") => "Operation failed",
        (_, "quick_commands_empty") => "No quick commands yet. Click Add below to create one.",
        (_, "logcat_start") => "Start capture",
        (_, "logcat_stop") => "Stop",
        (_, "logcat_pause") => "Pause",
        (_, "logcat_resume") => "Resume",
        (_, "logcat_clear") => "Clear",
        (_, "logcat_save") => "Save log",
        (_, "logcat_copy_visible") => "Copy visible",
        (_, "logcat_copy_selection") => "Copy selection",
        (_, "logcat_autoscroll") => "Auto-scroll",
        (_, "logcat_level") => "Level",
        (_, "logcat_level_all") => "All",
        (_, "logcat_streaming") => "Capturing",
        (_, "logcat_starting") => "Connecting to logcat…",
        (_, "logcat_idle") => "Not capturing",
        (_, "logcat_paused") => "Paused (new lines are dropped)",
        (_, "logcat_search_hint") => "Search tag or content…",
        (_, "logcat_line_count") => "Showing {visible} / {total} lines",
        (_, "layout_loading") => "Capturing view hierarchy… (busy screens may take seconds)",
        (_, "layout_empty") => "No snapshot yet. Click Refresh to capture the current screen.",
        (_, "layout_export") => "Export XML",
        (_, "layout_search_hint") => "Search class / id / text…",
        (_, "layout_node_count") => "Nodes",
        (_, "layout_attributes") => "Attributes",
        (_, "layout_no_selection") => "Select a node on the left to inspect it.",
        (_, "layout_copy_hint") => "Copy a text summary of this subtree",
        (_, "attr_class") => "Class",
        (_, "attr_resource_id") => "Resource ID",
        (_, "attr_text") => "Text",
        (_, "attr_content_desc") => "Content description",
        (_, "attr_package") => "Package",
        (_, "attr_bounds") => "Bounds (x, y, w, h)",
        (_, "attr_children") => "Children",
        (_, "attr_clickable") => "Clickable",
        (_, "attr_scrollable") => "Scrollable",
        (_, "attr_enabled") => "Enabled",
        (_, "attr_selected") => "Selected",
        (_, "attr_focused") => "Focused",
        (_, "attr_yes") => "Yes",
        (_, "attr_no") => "No",
        (_, "attr_disabled") => "Disabled",
        (_, "copy") => "Copy",
        (_, "webview_refresh_sockets") => "Refresh debug services",
        (_, "webview_sockets") => "Debug services (DevTools sockets)",
        (_, "webview_pages") => "Debuggable pages",
        (_, "webview_none_found") => {
            "No WebView debug service found. The app must enable \
setWebContentsDebuggingEnabled(true) and run an active WebView/browser."
        }
        (_, "webview_select_socket") => "Select a debug service to list its pages.",
        (_, "webview_no_pages") => "No debuggable pages on this debug service.",
        (_, "webview_col_title") => "Title",
        (_, "webview_col_url") => "URL",
        (_, "webview_col_type") => "Type",
        (_, "webview_col_action") => "Actions",
        (_, "webview_open_page") => "Open page",
        (_, "webview_open_devtools") => "Open DevTools",
        (_, "webview_copy_url") => "Copy debug URL",
        (_, "webview_debug_hint") => {
            "DevTools opens in your browser through a local port forward (DevTools protocol); \
forwards are cleaned up when the service list refreshes."
        }
        (_, "applications_install") => "Install APK…",
        (_, "applications_install_running") => "Installing APK…",
        (_, "applications_install_ok") => "APK installed",
        (_, "applications_drop_install") => "Drop to install the APK",
        (_, "applications.install_no_reason") => "APK install failed",
        (_, "applications.drop_needs_device") => "Select a device before installing an APK",
        (_, "wireless") => "Wireless debugging",
        (_, "wireless_hint") => "Pair, switch to wireless mode, and discover LAN debug services.",
        (_, "wireless_pair") => "Pair address",
        (_, "wireless_pair_go") => "Pair",
        (_, "wireless_pairing") => "Pairing…",
        (_, "wireless_pair_ok") => "Paired; now connect with the device IP.",
        (_, "wireless_code") => "Pairing code",
        (_, "wireless_tcpip") => "Wireless mode",
        (_, "wireless_tcpip_running") => "Switching to wireless mode…",
        (_, "wireless_tcpip_ok") => "Switched to wireless mode; connect with the device IP.",
        (_, "wireless_tcpip_hint") => {
            "Switch the current device to network adb (port 5555), then connect by device IP."
        }
        (_, "wireless_tcpip_need_device") => "Select a device first",
        (_, "wireless_mdns") => "Discover",
        (_, "wireless_mdns_hint") => "Lists the debug services currently advertised on the LAN.",
        (_, "wireless_connect") => "Connect",
        (_, "wireless_none") => "No debug services discovered.",
        (_, "mirror") => "Mirror",
        (_, "mirror_hint") => {
            "Mirrors the selected device's live screen into this window (video only, no touch injection)."
        }
        (_, "mirror_start") => "Start mirroring",
        (_, "mirror_stop") => "Stop mirroring",
        (_, "mirror_starting") => "Starting the on-device server…",
        (_, "mirror_running") => "Mirroring",
        (_, "mirror_native") => "Native resolution",
        (_, "mirror_need_device") => "Select an online device first",
        (_, "mirror_waiting") => "Waiting for the device video stream…",
        (_, "mirror_remote") => "Remote",
        (_, "mirror_key_power") => "Power",
        (_, "mirror_key_mute") => "Mute",
        (_, "mirror_key_play") => "Play",
        (_, "mirror_key_vol_up") => "Vol+",
        (_, "mirror_key_vol_down") => "Vol-",
        (_, "mirror_key_menu") => "Menu",
        (_, "mirror_key_home") => "Home",
        (_, "mirror_key_back") => "Back",
        (_, "mirror_record") => "Record",
        (_, "mirror_record_stop") => "Stop recording",
        (_, "mirror_recording") => "Recording",
        (_, "mirror_record_saved") => "Recording saved",
        (_, "mirror_need_mirror") => "Start mirroring first",
        (_, "mirror_record_frames") => "frames",
        (_, "mirror.jar_write_failed") => "Failed to write the mirror server temp file",
        (_, "mirror.push_failed") => "Failed to push the mirror server to the device",
        (_, "mirror.listen_failed") => "Failed to listen on a local port",
        (_, "mirror.forward_failed") => "Failed to set up the ADB port forward",
        (_, "mirror.shell_failed") => "Failed to start the on-device process",
        (_, "mirror.server_start_timeout") => "The on-device server did not start in time",
        (_, "mirror.stream_failed") => "Video stream error",
        (_, "mirror.codec_mismatch") => "The video stream is not H.264",
        (_, "mirror.record_empty") => "No frames were captured",
        (_, "mirror.record_not_running") => "No active mirroring session",
        (_, "mirror.record_write_failed") => "Failed to write the recording",
        (_, "runtime.task_failed") => "Background task failed",
        (_, "adb.devices.refresh_failed") => "Failed to refresh the device list",
        (_, "adb.endpoint.invalid") => "Invalid ADB endpoint",
        (_, "adb.endpoint.port_invalid") => "Invalid ADB port",
        (_, "device.serial.invalid") => "Invalid device serial",
        (_, "application.package.invalid") => "Invalid application package name",
        (_, "ai.not_configured") => "No AI provider is configured",
        (_, "ai.request_failed") => "AI request failed",
        (_, "ai.settings_invalid") => "Enter the AI endpoint and model name",
        (_, "file.name_not_utf8") => "The file name is not valid UTF-8",
        (_, "file.delete_confirmation_required") => "Confirm the deletion first",
        (_, "file.rename_destination_missing") => "Enter the new name",
        (_, "files.list_timeout") => "Listing the directory timed out",
        (_, "screenshot.decode_failed") => "Failed to decode the screenshot",
        (_, "screenshot.decode_task_failed") => "Screenshot decoding task failed",
        (_, "screenshot.dimensions_too_large") => "Screenshot dimensions exceed the limit",
        (_, "screenshot.rgba.invalid") => "Invalid screenshot pixel data",
        (_, "shell.input_routing_failed") => "Terminal input did not reach a session",
        (_, "performance_live_hint") => "Samples continuously, keeps the last 60 seconds",
        (_, "performance_waiting") => "Collecting performance data…",
        (_, "no_processes") => "No processes returned",
        (_, "processes_search_hint") => "Search name, PID, or user",
        (_, "processes_no_match") => "No matching processes",
        (_, "processes_sort_hint") => "Click to sort descending, click again to reset",
        (_, "pid") => "PID",
        (_, "process_name") => "Process",
        (_, "user") => "User",
        (_, "cpu") => "CPU",
        (_, "memory") => "Memory",
        (_, "resident") => "Resident",
        (_, "load_1m") => "Load (1m)",
        (_, "battery") => "Battery",
        (_, "performance_history") => "Performance history",
        (_, "assistant_ready") => "Ready",
        (_, "assistant_not_configured") => "Not configured",
        (_, "assistant_configure") => "Configure…",
        (_, "assistant_privacy_note") => {
            "No data leaves this machine until a provider is configured and a context grant is \
given. Streaming output is a planned milestone."
        }
        (_, "assistant_empty_hint") => {
            "Ask about the selected device, an ADB error, or a log line. The assistant has no \
access to device data until you grant it."
        }
        (_, "assistant_you") => "You",
        (_, "assistant_label") => "Assistant",
        (_, "assistant_waiting") => "Waiting for the assistant…",
        (_, "assistant_input_hint") => "Ask the assistant…",
        (_, "assistant_send") => "Send",
        (_, "assistant_send_hint") => "Enter to send · Shift+Enter for a new line",
        (_, "assistant_attachment_lines") => "lines",
        (_, "assistant_attachment_chars") => "chars",
        (_, "assistant_attachment_open") => "Open",
        (_, "assistant_long_input_hint") => "Long content is saved as a .txt attachment on send",
        (_, "ai_settings") => "AI Settings",
        (_, "ai_endpoint") => "Endpoint (base URL)",
        (_, "ai_model_name") => "Model name",
        (_, "ai_api_key") => "API key",
        (_, "ai_timeout_seconds") => "Timeout (seconds)",
        (_, "ai_save") => "Save & connect",
        (_, "ai_disable") => "Disable AI",
        (_, "ai_settings_hint") => {
            "Any OpenAI-compatible API works: OpenAI, DeepSeek, Zhipu GLM, Ollama, … The key is \
stored locally only."
        }
        (_, "win_minimize") => "Minimize",
        (_, "win_maximize") => "Maximize",
        (_, "win_restore") => "Restore",
        (_, "win_close") => "Close",
        (_, "file.list_unsupported_shell") => {
            "This device's shell has no usable printf command for reading directories"
        }
        (_, "file.exists_probe_failed") => {
            "Could not confirm whether the destination exists on this device"
        }
        (_, "settings.category.general") => "General",
        (_, "settings.category.device_adb") => "Devices & ADB",
        (_, "settings.category.terminal") => "Terminal",
        (_, "settings.category.files") => "Files",
        (_, "settings.category.screenshots") => "Screenshots",
        (_, "settings.category.ai") => "AI Assistant",
        (_, "settings.category.about") => "About",
        (_, "settings.category.general.description") => {
            "Personalize your experience and make debugging more efficient"
        }
        (_, "settings.category.device_adb.description") => {
            "Inspect the ADB installation and device connection details"
        }
        (_, "settings.category.terminal.description") => "How the terminal connects when it opens",
        (_, "settings.category.files.description") => "How files are displayed",
        (_, "settings.category.screenshots.description") => "Where screenshots are saved",
        (_, "settings.category.ai.description") => "Configure the AI provider, model and API key",
        (_, "settings.category.about.description") => {
            "Version information, changelog, project links and licenses"
        }
        (_, "settings.changelog.title") => "Changelog",
        (_, "settings.changelog.description") => {
            "Click a release to expand its additions, changes and fixes"
        }
        (_, "settings.changelog.released") => "Released",
        (_, "settings.changelog.unreleased") => "Unreleased",
        (_, "settings.changelog.added") => "Added",
        (_, "settings.changelog.changed") => "Changed",
        (_, "settings.changelog.fixed") => "Fixed",
        (_, "settings.changelog.removed") => "Removed",
        (_, "settings.changelog.english_note") => {
            "Release notes are currently available in Chinese only."
        }
        (_, "settings.changelog.load_more") => "Load more",
        (_, "settings.changelog.view_github") => "View on GitHub",
        (_, "settings.changelog.view_gitee") => "View on Gitee",
        (_, "settings.navigation.tagline") => "Android device debugging toolbox",
        (_, "settings.navigation.check_updates") => "Check for updates",
        (_, "switch_to_light") => "Switch to light theme",
        (_, "switch_to_dark") => "Switch to dark theme",
        (_, "settings.section.adb") => "ADB",
        (_, "settings.section.appearance") => "Appearance settings",
        (_, "settings.section.startup") => "Startup",
        (_, "settings.section.update") => "Updates",
        (_, "settings.section.files") => "File display",
        (_, "settings.section.screenshots") => "Screenshots",
        (_, "settings.section.screenshot_capture") => "Screenshots & capture",
        (_, "settings.section.terminal") => "Terminal",
        (_, "settings.section.quick_commands") => "Quick commands",
        (_, "settings.section.ai_provider") => "AI provider",
        (_, "settings.section.ai_privacy") => "Data & privacy",
        (_, "settings.section.about") => "About Fadb",
        (_, "settings.ai.provider") => "Provider",
        (_, "settings.ai.provider.openai") => "OpenAI",
        (_, "settings.ai.provider.deepseek") => "DeepSeek",
        (_, "settings.ai.provider.zhipu") => "Zhipu GLM",
        (_, "settings.ai.provider.ollama") => "Ollama",
        (_, "settings.ai.provider.custom") => "Custom",
        (_, "settings.ai.saved") => "AI settings applied; connecting…",
        (_, "settings.ai.disabled") => "AI service disabled",
        (_, "settings.current_version") => "Current version",
        (_, "settings.check_now") => "Check now",
        (_, "settings.update.idle") => "Not checked yet",
        (_, "settings.auto_connect_terminal_hint") => {
            "Connect the selected online device when opening the terminal panel"
        }
        (_, "settings.screenshot.browse") => "Browse…",
        (_, "settings.screenshot.apply") => "Apply",
        (_, "settings.screenshot.applied") => "Screenshot folder updated",
        (_, "settings.screenshot.invalid") => "Cannot use this folder: ",
        (_, "settings.screenshot.auto_capture") => "Capture automatically when the panel opens",
        (_, "settings.screenshot.auto_capture_hint") => {
            "Grab one screenshot immediately when entering the Screenshots module"
        }
        (_, "settings.screenshot.enabled") => "Enabled",
        (_, "settings.screenshot.continuous_count") => "Continuous shot count",
        (_, "settings.screenshot.continuous_count_hint") => "Total shots in one run (up to 1000)",
        (_, "settings.screenshot.continuous_interval") => "Interval",
        (_, "settings.screenshot.continuous_interval_hint") => {
            "Time between two consecutive screenshots"
        }
        (_, "settings.screenshot.count_unit") => "shots",
        (_, "settings.screenshot.interval_unit") => "seconds",
        (_, "settings.screenshot.limits_applied") => "Continuous capture settings applied",
        (_, "settings.screenshot.invalid_count") => "Count must be an integer from 1 to 1000",
        (_, "settings.screenshot.invalid_interval") => {
            "Interval must be an integer from 1 to 3600 seconds"
        }
        (_, "settings.screenshot.confirm_high_count") => {
            "More than 100 shots may use a lot of disk space. Continue?"
        }
        (_, "settings.screenshot.count_label") => "Count",
        (_, "settings.screenshot.interval_label") => "Interval",
        (_, "settings.screenshot.confirm_high_count_action") => "Confirm and apply",
        (_, "settings.screenshot.limits_hint") => "Allowed count range",
        (_, "screenshot_continuous_start") => "Continuous capture",
        (_, "screenshot_continuous_start_hint") => {
            "Capture repeatedly with the configured count and interval"
        }
        (_, "screenshot_continuous_stop") => "Stop continuous capture",
        (_, "screenshot_continuous_progress") => "Continuous capturing",
        (_, "screenshot_continuous_completed") => "Continuous capture finished, saved",
        (_, "screenshot_continuous_stopped") => "Continuous capture stopped, saved",
        (_, "screenshot_continuous_device_lost") => {
            "Device disconnected or changed, continuous capture stopped, saved"
        }
        (_, "screenshot_continuous_low_disk") => {
            "Not enough free disk space, continuous capture stopped, saved"
        }
        (_, "screenshot.low_disk_space") => "Not enough free disk space to save the screenshot",
        (_, "settings.back_to_app") => "Back to app",
        (_, "settings.about.links") => "Project links",
        (_, "settings.about.license") => "License",
        (_, "settings.footer.hint") => "Changes are saved automatically",
        (_, "settings.reset") => "Restore defaults",
        (_, "settings.reset_confirm") => "Restore this category's defaults?",
        (_, "settings.reset_confirm_action") => "Restore",
        _ => "",
    }
}

/// Official download page for the Android platform-tools (which ship adb).
/// Chinese uses Google's official China mirror domain, which stays reachable
/// on networks where developer.android.com does not.
#[must_use]
pub fn adb_download_url(language: Language) -> &'static str {
    match language {
        Language::Chinese => "https://developer.android.google.cn/tools/releases/platform-tools",
        Language::English => "https://developer.android.com/tools/releases/platform-tools",
    }
}

/// Localized title for a domain error: the translated message key, or the
/// raw key itself when no translation exists.
#[must_use]
pub fn error_title(language: Language, error: &BridgeError) -> String {
    match text(language, &error.message_key) {
        "" => error.message_key.clone(),
        translated => translated.to_owned(),
    }
}

/// Human-readable text for a domain error: localizes the message key when a
/// translation exists and keeps the raw key (plus detail) otherwise.
#[must_use]
pub fn error_text(language: Language, error: &BridgeError) -> String {
    let message = error_title(language, error);
    if error.detail.is_empty() {
        message
    } else {
        format!("{message}: {}", error.detail)
    }
}

/// Extra localized guidance for domain errors whose raw detail alone is not
/// actionable; `None` for keys without guidance.
#[must_use]
pub fn error_hint(language: Language, error: &BridgeError) -> Option<&'static str> {
    match error.message_key.as_str() {
        "applications.install_no_reason" => Some(match language {
            Language::Chinese => {
                "adb 未返回失败原因。常见原因：设备屏幕上弹出的安装确认被拒绝或超时（小米/MIUI \
                 电视常见，请在设备上允许安装），或安装过程中网络连接中断；可重试一次。"
            }
            Language::English => {
                "adb reported no failure reason. Common causes: an on-device install \
                 confirmation was denied or timed out (common on Xiaomi/MIUI TVs — allow the \
                 install on the device screen), or the connection dropped mid-install. Try again."
            }
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSISTANT_KEYS: &[&str] = &[
        "assistant",
        "assistant_ready",
        "assistant_not_configured",
        "assistant_configure",
        "assistant_privacy_note",
        "assistant_empty_hint",
        "assistant_you",
        "assistant_label",
        "assistant_waiting",
        "assistant_input_hint",
        "assistant_send",
        "assistant_send_hint",
        "assistant_attachment_lines",
        "assistant_attachment_chars",
        "assistant_attachment_open",
        "assistant_long_input_hint",
        "ai_settings",
        "ai_endpoint",
        "ai_model_name",
        "ai_api_key",
        "ai_timeout_seconds",
        "ai_save",
        "ai_disable",
        "ai_settings_hint",
    ];

    #[test]
    fn assistant_keys_translate_for_both_languages() {
        for language in [Language::English, Language::Chinese] {
            for key in ASSISTANT_KEYS {
                assert!(
                    !text(language, key).is_empty(),
                    "missing {key:?} translation for {language:?}"
                );
            }
        }
    }

    #[test]
    fn window_control_keys_translate_for_both_languages() {
        for language in [Language::English, Language::Chinese] {
            for key in ["win_minimize", "win_maximize", "win_restore", "win_close"] {
                assert!(
                    !text(language, key).is_empty(),
                    "missing {key:?} translation for {language:?}"
                );
            }
        }
    }

    const UPDATE_KEYS: &[&str] = &[
        "settings.check_updates",
        "settings.auto_check_updates",
        "settings.auto_check_updates_hint",
        "settings.auto_connect_terminal",
        "settings.file_size_unit",
        "update.checking",
        "update.up_to_date",
        "update.available",
        "update.open_releases",
        "update.check_failed",
        "update.check_failed_hint",
        "update.download",
        "update.cancel_download",
        "update.restart",
        "update.download_failed",
        "update.download_failed_hint",
        "update.cancelled",
        "update.checksum_failed",
        "update.stage_failed",
    ];

    #[test]
    fn update_keys_translate_for_both_languages() {
        for language in [Language::English, Language::Chinese] {
            for key in UPDATE_KEYS {
                assert!(
                    !text(language, key).is_empty(),
                    "missing {key:?} translation for {language:?}"
                );
            }
        }
    }

    const SETTINGS_KEYS: &[&str] = &[
        "settings.category.general",
        "settings.category.device_adb",
        "settings.category.terminal",
        "settings.category.files",
        "settings.category.screenshots",
        "settings.category.ai",
        "settings.category.about",
        "settings.category.general.description",
        "settings.category.device_adb.description",
        "settings.category.terminal.description",
        "settings.category.files.description",
        "settings.category.screenshots.description",
        "settings.category.ai.description",
        "settings.category.about.description",
        "settings.changelog.title",
        "settings.changelog.description",
        "settings.changelog.released",
        "settings.changelog.unreleased",
        "settings.changelog.added",
        "settings.changelog.changed",
        "settings.changelog.fixed",
        "settings.changelog.removed",
        "settings.changelog.english_note",
        "settings.changelog.load_more",
        "settings.changelog.view_github",
        "settings.changelog.view_gitee",
        "settings.navigation.tagline",
        "settings.navigation.check_updates",
        "switch_to_light",
        "switch_to_dark",
        "settings.section.adb",
        "settings.section.appearance",
        "settings.section.startup",
        "settings.section.update",
        "settings.section.files",
        "settings.section.screenshots",
        "settings.section.screenshot_capture",
        "settings.section.terminal",
        "settings.section.quick_commands",
        "settings.section.ai_provider",
        "settings.section.ai_privacy",
        "settings.section.about",
        "settings.ai.provider",
        "settings.ai.provider.openai",
        "settings.ai.provider.deepseek",
        "settings.ai.provider.zhipu",
        "settings.ai.provider.ollama",
        "settings.ai.provider.custom",
        "settings.ai.saved",
        "settings.ai.disabled",
        "settings.current_version",
        "settings.check_now",
        "settings.update.idle",
        "settings.auto_connect_terminal_hint",
        "settings.screenshot.browse",
        "settings.screenshot.apply",
        "settings.screenshot.applied",
        "settings.screenshot.invalid",
        "settings.screenshot.auto_capture",
        "settings.screenshot.auto_capture_hint",
        "settings.screenshot.enabled",
        "settings.screenshot.continuous_count",
        "settings.screenshot.continuous_count_hint",
        "settings.screenshot.continuous_interval",
        "settings.screenshot.continuous_interval_hint",
        "settings.screenshot.count_unit",
        "settings.screenshot.interval_unit",
        "settings.screenshot.limits_applied",
        "settings.screenshot.invalid_count",
        "settings.screenshot.invalid_interval",
        "settings.screenshot.confirm_high_count",
        "settings.screenshot.count_label",
        "settings.screenshot.interval_label",
        "settings.screenshot.confirm_high_count_action",
        "settings.screenshot.limits_hint",
        "settings.back_to_app",
        "settings.about.links",
        "settings.about.license",
        "settings.footer.hint",
        "settings.reset",
        "settings.reset_confirm",
        "settings.reset_confirm_action",
        "settings.screenshot_directory",
        "settings.screenshot_directory_hint",
    ];

    #[test]
    fn settings_keys_translate_for_both_languages() {
        for language in [Language::English, Language::Chinese] {
            for key in SETTINGS_KEYS {
                assert!(
                    !text(language, key).is_empty(),
                    "missing {key:?} translation for {language:?}"
                );
            }
        }
    }

    const APPLICATION_KEYS: &[&str] = &[
        "applications",
        "applications_hint",
        "app_filter_third",
        "app_filter_system",
        "app_filter_all",
        "apps_search_hint",
        "no_applications",
        "app_badge_system",
        "app_badge_frozen",
        "app_details_hint",
        "app_info",
        "app_version",
        "app_target_sdk",
        "app_min_sdk",
        "app_installer",
        "app_first_install",
        "app_last_update",
        "app_apk_path",
        "app_permissions",
        "app_permissions_none",
        "app_details_unavailable",
        "app_open",
        "app_force_stop",
        "app_clear_data",
        "app_freeze",
        "app_unfreeze",
        "app_uninstall",
        "app_action_running",
        "app_confirm_clear_title",
        "app_confirm_clear_body",
        "app_confirm_uninstall_title",
        "app_confirm_uninstall_body",
        "confirm",
        "cancel",
    ];

    #[test]
    fn application_keys_translate_for_both_languages() {
        for language in [Language::English, Language::Chinese] {
            for key in APPLICATION_KEYS {
                assert!(
                    !text(language, key).is_empty(),
                    "missing {key:?} translation for {language:?}"
                );
            }
        }
    }

    const FILES_KEYS: &[&str] = &[
        "files_select_device",
        "files_back",
        "files_up",
        "files_go",
        "files_new_folder",
        "files_upload",
        "files_upload_dialog",
        "files_upload_invalid_name",
        "files_download",
        "files_download_dialog",
        "files_cancel_transfer",
        "files_loading",
        "files_name",
        "files_permissions",
        "files_type",
        "files_size",
        "files_modified",
        "files_filter",
        "files_empty",
        "files_no_match",
        "files_kind_file",
        "files_kind_directory",
        "files_kind_symlink",
        "files_kind_other",
        "files_rename",
        "files_delete",
        "files_transferring",
        "files_transfer_uploading",
        "files_transfer_downloading",
        "files_overwrite_remote_title",
        "files_overwrite_local_title",
        "files_overwrite_body",
        "files_replace",
        "files_delete_title",
        "files_delete_body",
        "files_invalid_name",
        "files_enter",
        "files_copy_path",
    ];

    const SCREENSHOT_KEYS: &[&str] = &[
        "screenshot_capture",
        "screenshot_retake",
        "screenshot_save_png",
        "screenshot_open_directory",
        "screenshot_fit",
        "screenshot_actual",
        "screenshot_copy_image",
        "screenshot_capturing",
        "screenshot_hint",
        "screenshot_saved",
        "screenshot_pixels",
        "screenshot_continuous_start",
        "screenshot_continuous_start_hint",
        "screenshot_continuous_stop",
        "screenshot_continuous_progress",
        "screenshot_continuous_completed",
        "screenshot_continuous_stopped",
        "screenshot_continuous_device_lost",
        "screenshot_continuous_low_disk",
    ];

    const SHELL_KEYS: &[&str] = &[
        "shell_title",
        "shell_session",
        "shell_new_session",
        "shell_close_session",
        "shell_status_disconnected",
        "shell_status_connecting",
        "shell_status_connected",
        "shell_status_closing",
        "shell_status_exited",
        "shell_status_failed",
        "shell_hint",
        "shell_scroll_lines",
        "shell_scroll_bottom",
        "shell_disconnect",
        "shell_clear_display",
        "shell_copy_visible",
        "shell_copy_selection",
        "shell_paste",
        "shell_focus_terminal",
        "shell_select_online",
        "shell_empty_hint",
    ];

    const LOGCAT_KEYS: &[&str] = &[
        "logcat_start",
        "logcat_stop",
        "logcat_pause",
        "logcat_resume",
        "logcat_clear",
        "logcat_save",
        "logcat_copy_visible",
        "logcat_copy_selection",
        "logcat_autoscroll",
        "logcat_level",
        "logcat_level_all",
        "logcat_streaming",
        "logcat_starting",
        "logcat_idle",
        "logcat_paused",
        "logcat_search_hint",
        "logcat_line_count",
    ];

    const LAYOUT_KEYS: &[&str] = &[
        "layout_loading",
        "layout_empty",
        "layout_export",
        "layout_search_hint",
        "layout_node_count",
        "layout_attributes",
        "layout_no_selection",
        "layout_copy_hint",
        "attr_class",
        "attr_resource_id",
        "attr_text",
        "attr_content_desc",
        "attr_package",
        "attr_bounds",
        "attr_children",
        "attr_clickable",
        "attr_scrollable",
        "attr_enabled",
        "attr_selected",
        "attr_focused",
        "attr_yes",
        "attr_no",
        "attr_disabled",
        "copy",
    ];

    const WEBVIEW_KEYS: &[&str] = &[
        "webview_refresh_sockets",
        "webview_sockets",
        "webview_pages",
        "webview_none_found",
        "webview_select_socket",
        "webview_no_pages",
        "webview_col_title",
        "webview_col_url",
        "webview_col_type",
        "webview_col_action",
        "webview_open_page",
        "webview_open_devtools",
        "webview_copy_url",
        "webview_debug_hint",
    ];

    const APPLICATIONS_KEYS: &[&str] = &[
        "applications_install",
        "applications_install_running",
        "applications_install_ok",
    ];

    const WIRELESS_KEYS: &[&str] = &[
        "wireless",
        "wireless_hint",
        "wireless_pair",
        "wireless_pair_go",
        "wireless_pairing",
        "wireless_pair_ok",
        "wireless_code",
        "wireless_tcpip",
        "wireless_tcpip_running",
        "wireless_tcpip_ok",
        "wireless_tcpip_hint",
        "wireless_tcpip_need_device",
        "wireless_mdns",
        "wireless_mdns_hint",
        "wireless_connect",
        "wireless_none",
    ];

    const MIRROR_KEYS: &[&str] = &[
        "mirror",
        "mirror_hint",
        "mirror_start",
        "mirror_stop",
        "mirror_starting",
        "mirror_running",
        "mirror_native",
        "mirror_need_device",
        "mirror_waiting",
        "mirror_remote",
        "mirror_key_power",
        "mirror_key_mute",
        "mirror_key_play",
        "mirror_key_vol_up",
        "mirror_key_vol_down",
        "mirror_key_menu",
        "mirror_key_home",
        "mirror_key_back",
        "mirror_record",
        "mirror_record_stop",
        "mirror_recording",
        "mirror_record_saved",
        "mirror_need_mirror",
        "mirror_record_frames",
    ];

    const OVERVIEW_KEYS: &[&str] = &[
        "overview_na",
        "overview_not_loaded",
        "overview_unauthorized",
        "overview_offline",
        "overview_unknown_state",
        "overview_cpu_cores",
        "overview_field_name",
        "overview_field_brand",
        "overview_field_model",
        "overview_field_serial",
        "overview_field_android",
        "overview_field_kernel",
        "overview_field_cpu",
        "overview_field_memory",
        "overview_field_storage",
        "overview_field_battery",
        "overview_field_physical",
        "overview_field_resolution",
        "overview_field_font",
        "overview_field_wifi",
        "overview_field_ip",
        "overview_field_mac",
    ];

    #[test]
    fn files_screenshot_shell_keys_translate_for_both_languages() {
        for language in [Language::English, Language::Chinese] {
            for key in FILES_KEYS
                .iter()
                .chain(SCREENSHOT_KEYS)
                .chain(SHELL_KEYS)
                .chain(LOGCAT_KEYS)
                .chain(LAYOUT_KEYS)
                .chain(WEBVIEW_KEYS)
                .chain(APPLICATIONS_KEYS)
                .chain(WIRELESS_KEYS)
                .chain(MIRROR_KEYS)
                .chain(OVERVIEW_KEYS)
                .chain(
                    [
                        "refresh",
                        "confirm",
                        "cancel",
                        "connect",
                        "copy",
                        "navigation_collapse",
                        "navigation_expand",
                        "recent_endpoint_hint",
                        "endpoint_keep",
                        "endpoint_unkeep",
                        "endpoint_keep_hint",
                        "devices_auto_refresh",
                        "selected",
                        "state_online",
                        "state_offline",
                        "state_unauthorized",
                        "state_unknown",
                        "settings.screenshot_directory",
                        "settings.screenshot_directory_hint",
                    ]
                    .iter(),
                )
            {
                assert!(
                    !text(language, key).is_empty(),
                    "missing {key:?} translation for {language:?}"
                );
            }
        }
    }

    const MESSAGE_KEYS: &[&str] = &[
        "adb.cancelled",
        "adb.command_failed",
        "adb.devices.invalid_line",
        "adb.not_found",
        "adb.output_limit",
        "adb.read_failed",
        "adb.spawn_failed",
        "adb.stderr_missing",
        "adb.stdout_missing",
        "adb.timed_out",
        "adb.wait_failed",
        "adb.mdns_failed",
        "adb.pair_failed",
        "adb.tcpip_failed",
        "device.generation_changed",
        "device.not_found",
        "device.unavailable",
        "file.create_directory_failed",
        "file.delete_failed",
        "file.delete_invalid",
        "file.delete_not_regular_file",
        "file.download_failed",
        "file.exists_probe_failed",
        "file.list_failed",
        "file.list_invalid_record",
        "file.list_no_output",
        "file.list_not_directory",
        "file.list_unreadable",
        "file.list_unsupported_shell",
        "file.local_exists",
        "file.local_source_missing",
        "file.local_source_not_file",
        "file.local_symlink_refused",
        "file.path.component_invalid",
        "file.path.escapes_root",
        "file.path.invalid",
        "file.remote_exists",
        "file.rename_failed",
        "file.rename_invalid",
        "file.upload_failed",
        "screenshot.capture_failed",
        "screenshot.dimensions.invalid",
        "screenshot.invalid_png",
        "screenshot.save_failed",
        "screenshot.low_disk_space",
        "screenshot.open_directory_failed",
        "shell.already_closed",
        "shell.close_timed_out",
        "shell.input.empty",
        "shell.input.too_large",
        "shell.kill_failed",
        "shell.pipe_missing",
        "shell.read_failed",
        "shell.size.invalid",
        "shell.spawn_failed",
        "shell.wait_failed",
        "shell.write_failed",
        "shell.session_not_found",
        "shell.input_queue_full",
        "runtime.shell_registry_unavailable",
        "runtime.command_queue_full",
        "layout.dump_failed",
        "layout.parse_failed",
        "logcat.spawn_failed",
        "logcat.wait_failed",
        "webview.forward_failed",
        "webview.pages_unreachable",
        "applications.install_failed",
        "applications.install_no_reason",
        "applications.drop_needs_device",
        "device.target_stale",
        "wireless.pair_invalid",
        "mirror.codec_mismatch",
        "mirror.record_empty",
        "mirror.record_not_running",
        "mirror.record_write_failed",
        "mirror.forward_failed",
        "mirror.jar_write_failed",
        "mirror.listen_failed",
        "mirror.push_failed",
        "mirror.server_start_timeout",
        "mirror.shell_failed",
        "mirror.stream_failed",
        "runtime.task_failed",
        "adb.devices.refresh_failed",
        "adb.endpoint.invalid",
        "adb.endpoint.port_invalid",
        "device.serial.invalid",
        "application.package.invalid",
        "ai.not_configured",
        "ai.request_failed",
        "ai.settings_invalid",
        "file.name_not_utf8",
        "file.delete_confirmation_required",
        "file.rename_destination_missing",
        "files.list_timeout",
        "screenshot.decode_failed",
        "screenshot.decode_task_failed",
        "screenshot.dimensions_too_large",
        "screenshot.rgba.invalid",
        "shell.input_routing_failed",
    ];

    #[test]
    fn message_keys_have_chinese_translations() {
        for key in MESSAGE_KEYS {
            assert!(
                !text(Language::Chinese, key).is_empty(),
                "missing Chinese translation for {key:?}"
            );
        }
    }

    #[test]
    fn error_text_localizes_known_keys_and_falls_back_to_raw_key() {
        let known = BridgeError::new(fadb_domain::ErrorCode::AdbFailed, "adb.timed_out", "5s");
        assert_eq!(
            error_text(Language::Chinese, &known),
            "ADB 命令执行超时: 5s"
        );
        assert_eq!(error_text(Language::English, &known), "adb.timed_out: 5s");

        let unknown = BridgeError::new(fadb_domain::ErrorCode::Internal, "future.key", "boom");
        assert_eq!(error_text(Language::Chinese, &unknown), "future.key: boom");

        let silent = BridgeError::new(fadb_domain::ErrorCode::Internal, "adb.cancelled", "");
        assert_eq!(error_text(Language::Chinese, &silent), "操作已取消");
    }
}
