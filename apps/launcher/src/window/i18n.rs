use super::{console, diagnostics};
use dtnext_i18n::Locale;

pub(crate) fn apply(locale: Locale) {
    gpui_component::set_locale(match locale {
        Locale::ZhCn => "zh-CN",
        Locale::EnUs => "en",
    });
}

pub(crate) fn is_english() -> bool {
    &*gpui_component::locale() == "en"
}

pub(super) fn diagnostic(message: &str) -> String {
    if is_english() && let Some(text) = dtnext_i18n::admin::english(message) {
        return text;
    }
    tr(message).to_owned()
}

pub(crate) fn error_text(error: &anyhow::Error) -> String {
    if !is_english() {
        return format!("{error:#}");
    }
    error
        .chain()
        .map(|cause| diagnostic(&cause.to_string()))
        .collect::<Vec<_>>()
        .join(": ")
}

pub(crate) fn tr(zh: &str) -> &str {
    if !is_english() {
        return zh;
    }
    match zh {
        "资源时间未知" => "Unknown resource date",
        "启动台" => "Home",
        "资源版本" => "Resources",
        "存档管理" => "Saves",
        "客户端" => "Client",
        "服务端" => "Server",
        "运行日志" => "Logs",
        "官服抓包" => "Live capture",
        "账号自动化" => "Automation",
        "启动账号自动化" => "Start automation",
        "停止账号自动化" => "Stop automation",
        "将运行此目录里的 checkin。原有计划会立即检查，可能补跑错过的任务。关闭启动器后仍会定时运行。" => {
            "This starts checkin from the selected folder. It checks schedules immediately and may catch up on missed runs. The scheduler stays active after you close the launcher."
        }
        "将同时关闭实时会话、中断正在执行的任务并暂停定时计划。再次启动后恢复调度。" => {
            "This closes live sessions, interrupts active runs and pauses schedules until the next start."
        }
        "checkin 用户名" => "checkin username",
        "checkin 管理员或成员口令" => "checkin password",
        "选择 checkin 根目录" => "Select the checkin project folder",
        "请输入 checkin 口令" => "Enter your checkin password",
        "正在登录 checkin…" => "Signing in to checkin…",
        "正在退出 checkin…" => "Signing out of checkin…",
        "正在启动 checkin…" => "Starting checkin…",
        "正在停止 checkin…" => "Stopping checkin…",
        "请至少选择一个账号和一项任务。" => "Select at least one account and one task.",
        "正在提交运行请求…" => "Submitting run…",
        "已开始运行，可在运行记录中查看进度。" => "Started. Open run history to follow progress.",
        "演练仍会登录外部账号并同步档案，可能影响其他设备的登录状态。" => {
            "A dry run signs in to the selected accounts and syncs profiles. This may affect sessions on other devices."
        }
        "将真实登录并按账号配置执行所选任务，可能消耗游戏资源或导致账号受限。请确认已获得账号授权。" => {
            "This signs in and performs the selected tasks according to account settings. It may spend resources or result in account restrictions. Confirm you have permission to use these accounts."
        }
        "支持官服、B 服、国际服、日服、韩服和森空岛。账号、排班、养成目标、任务编排和通知均沿用 checkin 配置。" => {
            "Use checkin settings for accounts, shifts, progression goals, task sequences and notifications across CN, Bilibili, Global, JP, KR and Skland."
        }
        "请选择已安装依赖的 checkin 目录，需 Node.js 22 或更高版本。启动时会检查已有定时计划。" => {
            "Select a checkin folder with its dependencies installed. Requires Node.js 22 or later. Existing schedules are checked at startup."
        }
        "确认演练" => "Confirm dry run",
        "确认正式运行" => "Confirm live run",
        "外部账号" => "External accounts",
        "任务范围" => "Tasks",
        "开始演练" => "Start dry run",
        "演练" => "Dry run",
        "正式运行" => "Run now",
        "账号与编排" => "Accounts & tasks",
        "实时模式" => "Live",
        "运行记录" => "Run history",
        "定时与通知" => "Schedules & alerts",
        "首次使用" => "First-time setup",
        "在浏览器中创建 checkin 管理员、添加外部账号并设置计划。完成后回到此页登录。" => {
            "Create a checkin administrator, add accounts and set schedules in your browser. Then return here to sign in."
        }
        "打开初始化向导" => "Open setup",
        "登录 checkin" => "Sign in to checkin",
        "使用 checkin 控制台账号。游戏账号和密码只在原版控制台管理。" => {
            "Use your checkin console credentials here. Manage game credentials in the original console."
        }
        "登录" => "Sign in",
        "未启用" => "Disabled",
        "今日进度" => "Today",
        "本次运行" => "View run",
        "全选" => "Select all",
        "请先到「账号与编排」添加并启用账号。" => "Add and enable accounts under Accounts & tasks.",
        "仅筛选本次任务，仍遵循各账号的开关、顺序和执行条件。" => {
            "This selection applies once. Each account keeps its task settings, order and conditions."
        }
        "设置" => "Settings",
        "启动器" => "Launcher",
        "启动器已就绪" => "Launcher ready",
        "游戏安装目录配置缺少路径" => "The game folder setting has no path",
        "客户端检测结果无效" => "Invalid client inspection result",
        "未找到客户端" => "Client not found",
        "插件配置结果无效" => "Invalid plugin configuration result",
        "正在检测本机资源版本…" => "Checking local resources…",
        "正在检查本地组件…" => "Checking local components…",
        "正在离线构建客户端桥和插件配置工具…" => {
            "Building the client bridge and plugin tools offline…"
        }
        "正在离线构建本地服务和工具…" => {
            "Building the local server and tools offline…"
        }
        "请先选择游戏目录并核对客户端桥安装状态" => {
            "Choose the game folder and check the client bridge installation first"
        }
        "正在保存插件配置…" => "Saving plugin settings…",
        "正在读取插件配置…" => "Loading plugin settings…",
        "插件配置已提交，请勿重复提交" => {
            "Plugin settings submitted. Do not submit again."
        }
        "已读取插件配置" => "Plugin settings loaded",
        "深海" => "Deep sea",
        "日光" => "Daylight",
        "高对比度" => "High contrast",
        "自定义" => "Custom",
        "恢复默认" => "Reset defaults",
        "外观主题" => "Theme",
        "启动与窗口" => "Startup and window",
        "默认页面" => "Start page",
        "启动游戏后最小化" => "Minimize on game launch",
        "关于" => "About",
        "检查更新" => "Check for updates",
        "输入存档名称" => "Enter a save name",
        "请使用六位十六进制颜色值" => "Enter a six-digit hex color",
        "文字与背景、面板的对比度需达到 4.5" => {
            "Text must have a contrast ratio of at least 4.5 against the background and panels"
        }
        "正在处理客户端桥…" => "Setting up the client bridge…",
        "正在重启服务…" => "Restarting the server…",
        "正在保存并停止服务…" => "Saving progress and stopping the server…",
        "正在准备更新…" => "Preparing the update…",
        "已安排更新" => "Update scheduled",
        "选择服务器" => "Choose a server",
        "切换服务实例" => "Switch server instance",
        "选择存档" => "Choose a save",
        "重命名存档" => "Rename save",
        "新建存档" => "New save",
        "保存" => "Save",
        "官服只读导入" => "Read-only import from official server",
        "自定义主题" => "Custom theme",
        "应用主题" => "Apply theme",
        "客户端检测结果" => "Client details",
        "插件配置 · 只读" => "Plugin settings · Read only",
        "插件管理" => "Plugins",
        "请先退出游戏。确认后将更改以下游戏目录的客户端桥。" => {
            "Exit the game first. Confirm to change the client bridge in the folder below."
        }
        "客户端桥" => "Client bridge",
        "更新" => "Update",
        "安装" => "Install",
        "更新包校验通过" => "Update verified",
        "安排更新" => "Schedule update",
        "取消" => "Cancel",
        "全部" => "All",
        "日志路径经过重解析点" => "The log path crosses a reparse point",
        "搜索日志" => "Search logs",
        "已暂停" => "Paused",
        "实时更新" => "Live",
        "继续" => "Resume",
        "暂停" => "Pause",
        "全部级别" => "All levels",
        "导出日志" => "Export logs",
        "已导出筛选后的日志" => "Filtered logs exported",
        "时间" => "Time",
        "级别" => "Level",
        "来源" => "Source",
        "消息" => "Message",
        "暂无匹配日志" => "No matching logs",
        "打开日志目录" => "Open log folder",
        "自动滚动" => "Auto-scroll",
        "满配测试档" => "Maxed test save",
        "普通存档" => "Standard save",
        "桌面配置目录被重定向" => "The preferences folder was redirected",
        "正在检测本地环境…" => "Checking the local environment…",
        "已检测到客户端" => "Client detected",
        "正在更新本地库…" => "Updating the library…",
        "已更新本地库" => "Library updated",
        "请先检测客户端和资源版本" => "Check the client and resource versions first",
        "正在从本机客户端生成并校验资源包…" => {
            "Building and verifying a content pack from the local client…"
        }
        "已获取并选用本机资源包" => "Local content pack ready and selected",
        "选择包含 release.json 的发布目录" => {
            "Choose a release folder containing release.json"
        }
        "选择包含 gacha_table.json 的表结构目录" => {
            "Choose a schema folder containing gacha_table.json"
        }
        "选择游戏安装目录" => "Choose the game folder",
        "选择桌面更新包 ZIP" => "Choose a desktop update ZIP",
        "请选择包含 gacha_table.json 的本机表结构目录" => {
            "Select a local schema folder containing gacha_table.json"
        }
        "正在核对客户端…" => "Checking the client…",
        "已保存安装目录" => "Game folder saved",
        "正在校验更新包…" => "Verifying the update…",
        "请先选择游戏安装目录" => "Choose the game folder first",
        "请先安装或更新匹配的客户端桥" => {
            "Install or update the matching client bridge first"
        }
        "正在启动游戏…" => "Launching the game…",
        "正在启动服务…" => "Starting the server…",
        "已启动游戏" => "Game launched",
        "本地服务已启动" => "Local server started",
        "请先启动当前存档的本地服务" => "Start the local server for this save first",
        "正在创建备份…" => "Creating backup…",
        "正在读取备份…" => "Loading backups…",
        "备份已创建，列表刷新失败，请重新打开备份记录" => {
            "Backup created, but the list could not refresh. Reopen Backups."
        }
        "已创建备份" => "Backup created",
        "未找到用于比对的本地 DLL，无法检查更新。" => {
            "No local DLL available to check for updates."
        }
        "安装文件缺少代理加载器。" => "The installer is missing the proxy loader.",
        "本地安装文件已就绪。" => "Local installation files are ready.",
        "请先核对现有安装，再检查更新。" => {
            "Verify the current installation before checking for updates."
        }
        "本地构建与已安装的 DLL 不同，尚未替换。" => {
            "The local build differs from the installed DLL. Nothing has been replaced."
        }
        "已安装的 DLL 与本地构建一致。" => "The installed DLL matches the local build.",
        "插件配置工具可用。" => "The plugin configuration tool is available.",
        "已启用" => "Enabled",
        "已停用" => "Disabled",
        "使用默认值" => "Default",
        "已启用 · 只读" => "Enabled · Read only",
        "已停用 · 只读" => "Disabled · Read only",
        "构建只生成本地工具和安装文件，不会改动游戏目录。" => {
            "Building creates local tools and installation files. The game folder stays unchanged."
        }
        "构建本地组件" => "Build components",
        "请从完整桌面包中恢复缺少的组件。" => {
            "Restore missing components from the full desktop package."
        }
        "本地服" => "Local",
        "官服" => "Official",
        "背景" => "Background",
        "面板" => "Panel",
        "文字" => "Text",
        "强调色" => "Accent",
        "游戏安装目录" => "Game folder",
        "选择本机国服 PC 客户端" => "Choose the Chinese PC client",
        "客户端表结构" => "Client schemas",
        "选择包含 gacha_table.json 的目录" => "Choose a folder containing gacha_table.json",
        "从本机游戏文件离线生成资源包，校验通过后自动选用。游戏目录保持不变。" => {
            "Build a content pack offline from the local game files and select it once verified. The game folder stays unchanged."
        }
        "获取并使用" => "Build and use",
        "首次获取需要与客户端版本匹配的表结构。也可以将表结构放入 data/schemas。" => {
            "The first build needs schemas for this client version. You can also put them in data/schemas."
        }
        "缺少 data-package，需要先构建本地服务和工具。" => {
            "Missing data-package. Build the local server and tools first."
        }
        "构建本地工具" => "Build local tools",
        "请先选择游戏安装目录。" => "Choose the game folder first.",
        "从本机客户端获取资源包" => "Get a content pack from the local client",
        "打开版本目录" => "Open folder",
        "版本详情" => "Version details",
        "校验资源" => "Verify files",
        "确认操作" => "Confirm action",
        "停止服务" => "Stop server",
        "保持当前资源，不切换其他版本。" => "Keep the current resource version.",
        "重启服务" => "Restart server",
        "应用所选资源；同一存档重启。" => {
            "Apply the selected resources and restart with the same save."
        }
        "应用资源并重启" => "Apply and restart",
        "资源选择已改变，请切回匹配发行或重新读取官服快照" => {
            "Resource selection changed. Switch back to the matching release or read a new official snapshot."
        }
        "本次官服快照对应的资源发行已不在本机库中" => {
            "The release for this official snapshot is no longer in the local library"
        }
        "只允许覆盖当前选中、正在运行且资源一致的本机托管档" => {
            "Only the selected running save managed by this launcher with matching resources can be replaced"
        }
        "本地存档已切换" => "The active local save changed",
        "满配测试档受保护，请新建官服导入档" => {
            "Maxed test saves are protected. Import into a new save."
        }
        "该存档已关联其他官服账号，请新建存档" => {
            "This save is linked to another official account. Create a new save."
        }
        "请先更新并选择与官服 Windows 一致的资源版本" => {
            "Update and select resources matching the official Windows client first"
        }
        "请先构建或更新本机 data-package 和服务端工具" => {
            "Build or update the local data-package and server tools first"
        }
        "正在官服登录并只读同步…" => {
            "Signing in for a read-only sync with the official server…"
        }
        "新本地存档名称" => "New local save name",
        "请输入 1–32 个字符的新存档名称" => {
            "Enter a new save name with 1–32 characters"
        }
        "请先启动拟覆盖的普通本地存档" => {
            "Start the standard local save you want to replace first"
        }
        "正在计算真实存档差异…" => "Comparing save data…",
        "正在保存确认的官服导入档…" => "Saving the confirmed import…",
        "新官服导入档已保存，可在存档管理选择；当前服务未切换。" => {
            "Save imported. Select it under Saves. The running server has not switched."
        }
        "这只是一次只读快照。不会保存登录会话、再次自动登录或修改官服账号。" => {
            "This is a read-only snapshot. The launcher will not keep your session, sign in again automatically or modify your official account."
        }
        "确认新建本地档" => "Create local save",
        "确认覆盖本地档" => "Replace local save",
        "覆盖会以本次官服快照替换整个本地进度（不是合并）。若预览后本地进度变化，写入将被拒绝。" => {
            "The official snapshot replaces all local progress. If local progress changes after the preview, the server will reject the write."
        }
        "不替换任何现有存档或满配模板；新档将单独登记。" => {
            "The new save is registered separately. Existing saves and maxed templates stay intact."
        }
        "项目" => "Field",
        "本地原值 → 导入后" => "Local → Imported",
        "等级" => "Level",
        "干员" => "Operators",
        "精二干员" => "Elite 2 operators",
        "已完成关卡" => "Stages cleared",
        "背包物品种类" => "Inventory item types",
        "已收邮件夹（不自动获取官服历史）" => "Mail folders (no past mail fetched)",
        "龙门币" => "LMD",
        "合成玉" => "Orundum",
        "源石（安卓）" => "Originite Prime (Android)",
        "源石（iOS）" => "Originite Prime (iOS)",
        "新增分区" => "Added partitions",
        "变更分区" => "Changed partitions",
        "移除分区" => "Removed partitions",
        "无" => "None",
        "返回选择目标" => "Back to destination",
        "选择新建本地可游玩存档（推荐）" => {
            "Create a playable local save (recommended)"
        }
        "预览新本地档" => "Preview new save",
        "预览覆盖差异" => "Preview changes",
        "如需覆盖已有普通档，请先启动所选本地服务。" => {
            "To replace an existing standard save, start the selected local server first."
        }
        "检查中…" => "Checking…",
        "可以开始记录" => "Ready to capture",
        "连接中…" => "Connecting…",
        "记录中" => "Recording",
        "自动导出状态不可用" => "Auto-export status unavailable",
        "自动导出失败，抓包继续。" => "Auto-export failed. Capture continues.",
        "抓包已停止；自动导出失败。" => "Capture stopped. Auto-export failed.",
        "抓包已停止；部分记录未返回。" => {
            "Capture stopped. Some records were unavailable."
        }
        "已停止抓包及自动导出。" => "Capture and auto-export stopped.",
        "选择 JSON/JSONL 日志" => "Choose a JSON or JSONL log",
        "导入日志" => "Import log",
        "没有符合筛选的已完成记录。" => "No completed records match these filters.",
        "自动导出已暂停" => "Auto-export paused",
        "先开始记录" => "Start recording first",
        "开启自动导出" => "Enable auto-export",
        "版本未知" => "Unknown version",
        "未检测到" => "Not detected",
        "检测中…" => "Checking…",
        "未选择客户端" => "No client selected",
        "正在查找游戏目录…" => "Looking for the game folder…",
        "尚未指定目录" => "No folder selected",
        "未读取插件配置" => "Plugin settings unavailable",
        " · 仅查看配置" => " · Read only",
        "更改目录" => "Change folder",
        "已安装" => "Installed",
        "安装桥" => "Install bridge",
        "更新桥" => "Update bridge",
        "重新检测" => "Check again",
        "安装位置" => "Installation folder",
        "客户端组件" => "Client components",
        "本地服务运行中" => "Local server running",
        "未发现本地服务" => "No local server found",
        "选择安装目录" => "Choose game folder",
        "获取资源包" => "Get pack",
        "官方服务器" => "Official server",
        "明日方舟" => "Arknights",
        "启动游戏" => "Launch game",
        "服务地址" => "Server address",
        "启动配置" => "Launch settings",
        "正在导入客户端公开动态及公共贴图…" => {
            "Importing public posts and images from the client…"
        }
        "当前资源" => "Active resources",
        "尚未选择资源" => "No resources selected",
        "从本机客户端获取，或导入已有的资源包" => {
            "Build a pack from the local client or import an existing one"
        }
        "客户端版本不符" => "Version mismatch",
        "已选择" => "Selected",
        "切换版本" => "Switch",
        "暂无其他本地版本" => "No other local versions",
        "本地资源库为空。点击「获取资源包」即可从游戏安装目录生成。" => {
            "The library is empty. Select Get pack to build one from your game folder."
        }
        "导入目录" => "Import",
        "本地资源" => "Local",
        "历史版本" => "History",
        "导入动态及公开图片" => "Import posts",
        "资源目录" => "Folder",
        "打开资源目录" => "Open folder",
        "首次获取或导入资源后会自动创建资源目录" => {
            "The resources folder is created when you first build or import a pack"
        }
        "正在校验资源文件…" => "Verifying resource files…",
        "资源校验通过" => "Resources verified",
        "当前存档" => "Active save",
        "尚无存档" => "No saves yet",
        "新建普通存档或满配测试档" => "Create a standard save or a maxed test save",
        "正在加载备份记录…" => "Loading backups…",
        "当前存档暂无备份记录。" => "No backups for this save yet.",
        "点击「新建存档」开始。" => "Select New save to get started.",
        "创建备份" => "Back up",
        "切换存档" => "Switch",
        "官服账号导入" => "Import account",
        "全部存档" => "All saves",
        "备份记录" => "Backups",
        "打开控制台" => "Open console",
        "运行中" => "Running",
        "本地服务" => "Local server",
        "应用所选资源并重启" => "Apply and restart",
        "仅查看" => "View only",
        "刷新状态" => "Refresh",
        "启动后关闭桌面窗口仍可继续运行" => {
            "The server keeps running after you close this window"
        }
        "启动服务" => "Start server",
        "游戏地址" => "Game",
        "管理地址" => "Admin",
        "地址已复制" => "Address copied",
        "连接信息" => "Connections",
        "切换实例" => "Switch",
        "查看日志" => "View logs",
        "运行配置" => "Configuration",
        "未选择" => "None selected",
        "上一页" => "Previous",
        "下一页" => "Next",
        "导入" => "Import",
        "未记录" => "Not recorded",
        "仅元数据" => "Metadata only",
        "可读字段" => "Readable fields",
        "超过上限" => "Size limit exceeded",
        "无法解析" => "Decoding failed",
        "请求与响应" => "Request and response",
        "检查中" => "Checking",
        "开始记录" => "Start",
        "停止记录" => "Stop",
        "停止中…" => "Stopping…",
        "导出" => "Export",
        "自动导出 ✓" => "Auto-export ✓",
        "自动导出 ○" => "Auto-export ○",
        "清空" => "Clear",
        "仅 PC；Android 不支持。" => "PC only. Android is unsupported.",
        "全部协议" => "All protocols",
        "全部来源" => "All sources",
        "实时官服" => "Official live",
        "选定日志" => "Selected log",
        "全部状态" => "All statuses",
        "等待响应" => "Pending",
        "完成 / 应用帧" => "Complete / App frames",
        "错误 / 超时 / 停止" => "Error / Timeout / Stopped",
        "全部方向" => "All directions",
        "仅 TCP 发送" => "TCP sent",
        "仅 TCP 接收" => "TCP received",
        "时间升序" => "Oldest first",
        "时间降序" => "Newest first",
        "界面语言" => "Language",
        "完成" => "Complete",
        "错误" => "Error",
        "超时" => "Timed out",
        "已停止" => "Stopped",
        "应用层帧" => "App frame",
        "启动官服" => "Launch official client",
        "DoctorateNext · 官服只读导入" => {
            "DoctorateNext · Read-only import from official server"
        }
        "请输入您自己的鹰角官服手机号和密码。仅向官方 HTTPS 服务登录并读取一次存档，不保存凭据、不执行游戏操作。登录可能影响其他设备的当前会话。" => {
            "Enter the phone number and password for your Hypergryph account. The launcher signs in to the official HTTPS service once to read your save. It does not store credentials or perform game actions. Signing in may affect sessions on other devices."
        }
        _ => console::i18n::english(zh)
            .or_else(|| diagnostics::english(zh))
            .unwrap_or(zh),
    }
}
