pub(super) fn english(key: &str) -> Option<&'static str> {
    Some(match key {
        "DoctorateNext · Dock 启动失败" => "DoctorateNext · Dock failed to start",
        "桌面窗口不接受启动参数" => "The launcher does not accept command-line arguments.",
        "无法访问桌面清单" => "Could not access the desktop manifest.",
        "桌面清单损坏，请从完整安装包修复" => {
            "The desktop manifest is damaged. Repair it using the full installation package."
        }
        "桌面清单版本不受支持" => "Unsupported desktop manifest version.",
        "这不是可用的 Windows 桌面包，请重新完整解压" => {
            "Invalid Windows desktop package. Extract the full archive again."
        }
        "桌面包不完整，未找到集成战略数据，请完整解压后重试" => {
            "Integrated Strategies data is missing. Extract the entire desktop package and try again."
        }
        "桌面包不完整，未找到掉落数据，请完整解压后重试" => {
            "Drop data is missing. Extract the entire desktop package and try again."
        }
        "发行包缺少 build-manifest.json，请修复当前版本" => {
            "The release package is missing build-manifest.json. Repair this installation."
        }
        "请完整解压 Windows 桌面包，或从开发仓库运行 cargo xtask run gui" => {
            "Extract the entire Windows desktop package or run cargo xtask run gui from the development repository."
        }
        "请检查 run/native-gpui/appearance.json" => "Check run/native-gpui/appearance.json.",
        "无法读取主题配置" => "Could not read the theme settings.",
        "主题配置格式无效" => "Invalid theme settings format.",
        "自定义主题颜色或对比度无效" => "Invalid custom theme colors or contrast.",
        "桌面偏好设置无效" => "Invalid desktop preferences.",
        "控制台插画没有可用帧" => "The console illustration has no usable frames.",
        "控制台插画尺寸无效" => "Invalid console illustration dimensions.",
        "桌面任务未正常完成" => "The launcher task did not finish successfully.",
        "桌面任务未返回有效结果" => "The launcher task did not return a valid result.",
        "任务参数格式错误" => "Invalid task argument format.",
        "缺少桌面任务名" => "Missing launcher task name.",
        "未知桌面任务" => "Unknown launcher task.",
        "目标缺少上级目录" => "The destination has no parent folder.",
        "目标目录无效" => "Invalid destination folder.",
        "无法读取进程启动时间" => "Could not read the process start time.",

        "手动选择" => "Manual selection",
        "现有客户端安装记录" => "Client installation record",
        "运行中的游戏" => "Running game",
        "鹰角启动器安装记录" => "Hypergryph launcher record",
        "常见安装目录" => "Common installation folders",
        "请选择本机完整国服安装目录。游戏主程序须通过鹰角签名检查。" => {
            "Select a complete Chinese installation on this PC. The game executable must have a valid Hypergryph signature."
        }
        "未找到国服 PC 客户端，请选择游戏目录。" => {
            "Chinese PC client not found. Select the game folder."
        }
        "找到多个安装，请选择要使用的游戏。" => {
            "Multiple installations found. Select the one to use."
        }
        "未唯一识别到签名通过的本机国服游戏，请选择目录。" => {
            "Could not identify a single signed Chinese client on this PC. Select the game folder."
        }
        "无法识别游戏版本。" => "Could not determine the game version.",
        "无法识别唯一的游戏版本，已取消私服启动。" => {
            "Could not identify a single game version. Private server launch canceled."
        }
        "组件或记录不匹配，暂停使用。先修复原客户端，再重新核验。" => {
            "The components and installation record do not match. Repair the original client and verify it again before use."
        }
        "当前为原版，已核对客户端签名和桥文件状态。" => {
            "Original client. The client signature and bridge file status have been verified."
        }
        "尚未读到游戏版本，不能判断适用性。" => {
            "Compatibility is unknown until the game version is available."
        }
        "已安装的桥文件与安装记录一致。" => "Installed bridge files match the installation record.",
        "资源包工具未能读取当前安装的资源版本，请重新检测游戏安装。" => {
            "The packaging tool could not read the installed resource version. Scan the game installation again."
        }
        "资源包工具返回的版本无效" => "The packaging tool returned an invalid version.",
        "请选择可验证的游戏目录。" => "Select a game folder that can be verified.",
        "请先选择可验证的游戏目录。" => "First select a game folder that can be verified.",
        "缺少客户端桥 DLL，请在客户端检测结果中构建本地组件，或修复桌面包。" => {
            "Client bridge DLL missing. Build local components from the client scan results or repair the desktop package."
        }
        "缺少代理加载器，请在客户端检测结果中构建本地组件，或修复桌面包。" => {
            "Proxy loader missing. Build local components from the client scan results or repair the desktop package."
        }
        "所选客户端桥未通过安装记录校验，未发送请求。" => {
            "The selected bridge failed installation verification. No request was sent."
        }
        "多个游戏进程，无法确定同步目标" => {
            "Multiple game processes are running. Could not determine which one to sync."
        }
        "无法确认游戏路径" => "Could not verify the game path.",
        "无法确认客户端安装目录" => "Could not verify the client installation folder.",
        "游戏服务已停止" => "The game server has stopped.",
        "未收到同步回执" => "No sync confirmation received.",
        "桥工具用途无效。" => "Invalid use of the bridge tool.",
        "未知的客户端桥操作" => "Unknown client bridge action.",
        "桥工具目录无效" => "Invalid bridge tool folder.",
        "缺少已安装桥的摘要" => "Missing checksum for the installed bridge.",
        "桥工具未提供所需命令" => "The bridge tool does not provide the required command.",
        "桥工具配置版本不受支持" => "Unsupported bridge tool configuration version.",
        "桥工具缺少战斗插件说明" => {
            "The bridge tool did not provide the battle plugin description."
        }
        "无法读取桥工具输出" => "Could not read the bridge tool output.",
        "桥工具输出异常" => "Unexpected bridge tool output.",
        "插件配置工具不可用" => "Plugin configuration tool unavailable",
        "缺少插件配置工具 il2cpp-bridge.exe。" => {
            "The plugin configuration tool il2cpp-bridge.exe is missing."
        }
        "没有找到与已安装 DLL 配套且支持本功能的桥工具，请一并更新客户端桥与命令行工具。" => {
            "No compatible tool for the installed DLL supports this feature. Update the client bridge and its command-line tool together."
        }
        "桥工具未及时返回。" => "The bridge tool timed out.",
        "桥工具检查失败。" => "The bridge tool check failed.",
        "请先在「客户端」选择可验证的本机游戏目录。" => {
            "First select a verifiable local game folder on the Client page."
        }
        "当前游戏没有通过校验的客户端桥，不能读取或修改插件配置。" => {
            "This installation has no verified client bridge. Plugin settings cannot be read or changed."
        }
        "没有插件配置文件，未创建或修改文件。" => {
            "No plugin configuration found. No files were created or changed."
        }
        "只能修改本页列出的插件选项。" => {
            "Only the plugin options listed on this page can be changed."
        }
        "插件配置格式不支持编辑。" => "This plugin configuration format cannot be edited.",
        "安全模式不能混合其他配置修改。" => {
            "Apply safe mode separately from other settings changes."
        }
        "恢复范围与预览不符，未改写。" => {
            "The plugins to restore differ from the preview. No changes were written."
        }
        "插件配置不是 v1，未改文件。" => {
            "The plugin configuration is not in v1 format. The file is unchanged."
        }
        "插件配置不是可安全读取的普通 JSON。" => {
            "The plugin configuration must be a regular JSON file that can be read safely."
        }
        "插件配置备份目录不安全，未改写。" => {
            "The plugin backup folder is unsafe. No changes were written."
        }
        "插件目录无效" => "Invalid plugin folder.",
        "插件配置请求无效。" => "Invalid plugin settings request.",
        "备份与原配置不符，未改写。" => {
            "The backup does not match the original settings. No changes were written."
        }
        "无法验证安全模式回执，未改写。" => {
            "Could not verify the safe mode response. No changes were written."
        }
        "插件配置嵌套层数超过上限。" => "The plugin configuration exceeds the nesting limit.",
        "插件配置超过大小上限。" => "The plugin configuration exceeds the size limit.",
        "配置没有变化。" => "Settings unchanged.",
        "已保存，下次启动游戏时生效。" => {
            "Saved. Changes take effect the next time you launch the game."
        }
        "已停用所列可选模块，下次启动生效，可在此恢复。" => {
            "The listed optional modules will be disabled at the next launch. You can restore them here."
        }
        "已恢复此前暂停的模块，下次启动生效。" => {
            "Previously disabled modules will be restored at the next launch."
        }
        "恢复范围已变化，请重新读取插件列表。" => {
            "The modules available to restore have changed. Reload the plugin list."
        }
        "请先退出游戏，未改动插件配置。" => "Exit the game first. Plugin settings are unchanged.",
        "配置已变化。请重新读取插件列表再修改。" => {
            "Settings have changed. Reload the plugin list before editing."
        }
        "配置或客户端状态已变化，未改写。" => {
            "The settings or client state changed. No changes were written."
        }
        "请在游戏内插件面板调整。" => "Change this in the in-game plugin panel.",
        "请在启动台选择服务器。" => "Select a server on the Home page.",
        "当前客户端桥不支持此选项。" => "The current client bridge does not support this option.",
        "客户端使用自定义插件配置路径，本页不会读取或改写该文件。" => {
            "The client uses a custom plugin configuration path. This page will leave that file untouched."
        }
        "插件配置不是有效的 UTF-8 JSON，未改动配置。" => {
            "The plugin configuration is not valid UTF-8 JSON. Settings are unchanged."
        }
        "插件配置未通过客户端桥的校验，未改写配置。" => {
            "The client bridge rejected the plugin settings. No changes were written."
        }

        "未知的启动方式" => "Unknown launch method.",
        "响应超过大小限制" => "The response exceeds the size limit.",
        "客户端桥文件过大。" => "The client bridge file is too large.",
        "第三方配置目录不能经过链接。" => {
            "The third-party settings folder path cannot contain links."
        }
        "插件配置必须为本机普通文件。" => "The plugin configuration must be a regular local file.",
        "本机连接配置无效。" => "Invalid local connection settings.",
        "原插件配置备份校验失败。" => {
            "Could not verify the backup of the original plugin settings."
        }
        "缺少原始配置备份" => "The backup of the original settings is missing.",
        "插件配置备份已变更。" => "The plugin settings backup has changed.",
        "连接状态目录无效。" => "Invalid connection status folder.",
        "请先正常退出游戏。" => "Exit the game normally first.",
        "上次客户端更新尚未结束。" => "The previous client update is still in progress.",
        "当前客户端桥不支持该模式，请先更新客户端桥。" => {
            "Update the client bridge to use this mode."
        }
        "请输入第三方服 HTTPS 域名，可带端口，不要带路径、账号或密钥" => {
            "Enter the third-party server's HTTPS domain and optional port. Omit paths, account names and keys."
        }
        "官服请用内置配置，第三方服不接受官服域名或 localhost" => {
            "Use the built-in profile for the official server. Third-party profiles cannot use official domains or localhost."
        }
        "正在检查第三方服的 HTTPS 和 Windows 版本…" => {
            "Checking the third-party server's HTTPS connection and Windows version…"
        }
        "第三方服需有效 HTTPS 证书及 Windows 版本接口，不能重定向。" => {
            "The third-party server needs a valid HTTPS certificate and a Windows version endpoint without redirects."
        }
        "正在启动第三方服会话…" => "Starting a third-party server session…",
        "现有插件配置无法解析，原文件保留。" => {
            "Could not read the plugin configuration. The original file was preserved."
        }
        "现有插件配置结构不兼容。" => "The current plugin configuration format is incompatible.",
        "插件配置已变化，请重新读取。" => "Plugin settings have changed. Reload them.",
        "插件配置已被修改，保留最新内容，未覆盖。" => {
            "Plugin settings changed. The latest changes were kept."
        }
        "DTNEXT_PLUGIN_CONFIG 指向其他文件，请先清除该环境变量。" => {
            "DTNEXT_PLUGIN_CONFIG points to another file. Clear that environment variable first."
        }
        "正在确认客户端配置…" => "Checking client settings…",
        "正在启动游戏客户端…" => "Launching the game client…",
        "连接配置已变化，未启动游戏。" => "Connection settings changed. The game did not launch.",
        "启动失败，恢复原配置失败" => {
            "Launch failed and the original settings could not be restored."
        }
        "需要当前桌面启动的本机服务。" => "Start a local server from this launcher first.",
        "本机服务已退出或身份已变化，请检查服务日志。" => {
            "The local server exited or was replaced. Check the server log."
        }
        "正在等待本机服务就绪并核对资源版本…" => {
            "Waiting for the local server and checking the resource version…"
        }
        "当前存档格式不兼容，请换用其他存档或新建存档。" => {
            "This save format is incompatible. Choose another save or create one."
        }
        "本机服务在就绪前已退出，请查看服务器详情中的日志。" => {
            "The local server exited during startup. Check the log in server details."
        }
        "本机服务返回的版本与所选发布不一致。" => {
            "The local server version does not match the selected release."
        }
        "首次初始化存档等待超时（5分钟）。本机服务可能仍在运行，请查看服务器日志。" => {
            "Save initialization timed out after 5 minutes. The local server may still be running. Check the server log."
        }
        "正在首次初始化存档，进程仍在运行（最长等待5分钟）…" => {
            "Initializing the save for the first time. The process is still running. Allow up to 5 minutes…"
        }
        "已安装资源与所选发布不匹配，请重新检测游戏安装。" => {
            "Installed resources do not match the selected release. Scan the game installation again."
        }
        "本窗口的服务已停止监听。" => "The server started by this window stopped listening.",
        "找不到装有已登记桥的游戏客户端。" => {
            "Could not find a game client with a registered bridge."
        }
        "客户端桥未安装或安装记录不匹配。" => {
            "The client bridge is missing or does not match the installation record."
        }
        "找不到预期的 Arknights.exe。" => "Arknights.exe was not found in the expected location.",
        "游戏需要管理员权限，请在 Windows 提示中确认…" => {
            "The game requires administrator privileges. Confirm the Windows prompt…"
        }
        "游戏需要管理员权限，但当前存在客户端连接环境变量；请清除覆盖变量后再启动。" => {
            "The game requires administrator privileges. Clear the environment variables that override the client connection settings before launching."
        }
        "Windows 未返回游戏进程句柄。" => "Windows did not return a game process handle.",
        "Windows 未返回游戏进程编号。" => "Windows did not return a game process ID.",
        "已取消 Windows 权限确认，未启动游戏。" => {
            "The Windows permission prompt was canceled. The game did not launch."
        }
        "Windows 未能以管理员权限启动游戏" => "Windows could not launch the game as administrator.",
        "其他窗口正在使用该功能，请稍后再试。" => {
            "Another window is using this feature. Try again later."
        }

        "正在启动漫游服务并核对时钟和资源…" => {
            "Starting the historical event server and checking its clock and resources…"
        }
        "历史活动正在运行，正常退出游戏后将自动停服并还原连接。" => {
            "The historical event is running. Exit the game normally to stop the server and restore your connection automatically."
        }
        "缺少本机服务地址" => "Missing local server address.",
        "常规本机服务不可用。" => "The regular local server is unavailable.",
        "缺少本机管理端口" => "Missing local admin port.",
        "缺少服务进程号" => "Missing server process ID.",
        "无法核对进程路径" => "Could not verify the process path.",
        "缺少本机服务位置" => "Missing local server path.",
        "找不到原常规私服监听进程。" => {
            "Could not find the original process listening on the regular private server port."
        }
        "无法读取常规私服主档阵容。" => {
            "Could not read the main save's roster from the regular private server."
        }
        "主档干员列表缺失" => "The main save is missing its operator roster.",
        "活动或存档槽标识无效。" => "Invalid event or save slot ID.",
        "漫游日期无效。" => "Invalid historical event date.",
        "漫游未通过时钟和资源版本检查。" => {
            "The historical event server failed the clock and resource version check."
        }
        "漫游服务退出失败，请查看日志。" => {
            "The historical event server failed to shut down. Check the log."
        }
        "启动超时设置无效。" => "Invalid startup timeout.",
        "游戏没有启动" => "The game did not start.",
        "当前客户端版本与此期不匹配。" => {
            "The current client version does not match this event period."
        }
        "游戏目录和桥安装状态不匹配。" => "The game folder does not match the bridge installation.",
        "未读到主档阵容，请明确选择初始阵容。" => {
            "Could not read the main save's roster. Choose a starting roster."
        }
        "漫游检查失败，请查看任务日志。" => "The historical event check failed. See the task log.",
        "历史活动检查超时，未启动服务。" => {
            "The historical event check timed out. The server did not start."
        }
        "内容包、清单、资源或槽位时间已变化，请重新检查。" => {
            "The content pack, manifest, resources or save slot time changed. Check again."
        }
        "漫游服务启动失败，请查看日志。" => {
            "The historical event server failed to start. Check the log."
        }
        "漫游服务还在保存，未强制结束进程。" => {
            "The historical event server is still saving. It was left running."
        }
        "缺少 dtnext.exe，请先构建服务" => "dtnext.exe is missing. Build the server first.",

        "没有生成该日志" => "No log generated",
        "最近 100 行以内，已脱敏" => "Up to 100 recent lines, with sensitive data redacted",
        "文件暂不可读取，刷新重试" => "File temporarily unavailable. Refresh to retry.",
        "Unity 当前日志" => "Current Unity log",
        "Unity 上次运行" => "Previous Unity session",
        "桥加载器" => "Bridge loader",
        "SDK 下载日志" => "SDK download log",
        "本机网络摘要" => "Local network summary",
        "仅本机 HTTP 方法、路径与响应状态，不显示请求正文" => {
            "Only local HTTP methods, paths and response codes are shown. Request bodies are hidden."
        }
        "无本机 HTTP 记录，可能未启用网络监视插件" => {
            "No local HTTP records. The network monitor plugin may be disabled."
        }
        "网络监视查询不可用" => "Network monitor unavailable",
        "Unity 实时事件" => "Live Unity events",
        "实时事件环最近记录" => "Recent events from the live buffer",
        "尚无事件，可能未启用 Unity 日志插件" => {
            "No events yet. The Unity log plugin may be disabled."
        }
        "事件环不可用" => "Event buffer unavailable",
        "桥不可用" => "Bridge unavailable",
        "等待状态超时" => "Timed out waiting for status.",
        "实时状态不可用" => "Live status unavailable.",
        "游戏目录不可用" => "Game folder unavailable.",
        "游戏未运行" => "Game is not running",
        "运行中的客户端与已校验的安装目录不一致" => {
            "The running client does not match the verified installation folder."
        }
        "实时状态接口未返回，仍可查看文件日志" => {
            "Live status did not respond. File logs are still available."
        }
        "检测到多个客户端，为避免读取错误进程，未查询桥" => {
            "Multiple clients detected. Skipped the bridge query to avoid reading the wrong process."
        }

        "不支持的导入类型。" => "Unsupported import type.",
        "导入目录不属于 DTNext 的本地报告目录。" => {
            "The import folder is outside the DTNext local reports folder."
        }
        "清理导入临时目录失败。" => "Could not remove the temporary import folder.",
        "干员名单嵌套层数超过上限。" => "The operator roster exceeds the nesting limit.",
        "录像 ZIP 目录异常或包含重复条目。" => {
            "The replay ZIP directory is invalid or contains duplicate entries."
        }
        "录像缺少唯一有效的 default_entry。" => {
            "The replay must contain exactly one valid default_entry."
        }
        "录像解压大小异常。" => "The extracted replay size differs from the expected size.",
        "录像内容不是可检查的 JSON。" => "The replay does not contain JSON that can be inspected.",
        "导入文件无效。" => "Invalid import file.",
        "官服未返回有效干员名单。" => "The official server did not return a valid operator roster.",
        "干员名单结构不受支持，未导入。" => {
            "Unsupported operator roster format. Nothing was imported."
        }
        "缺少有效的关卡 ID。" => "A valid stage ID is required.",
        "录像不是可识别的原生 ZIP。" => "The replay is not a recognized native ZIP file.",
        "录像 ZIP 不完整。" => "The replay ZIP is incomplete.",
        "连接客户端桥失败。请确认桥已安装并启用 local-service 插件。" => {
            "Could not connect to the client bridge. Check that it is installed and the local-service plugin is enabled."
        }
        "已取消导入。" => "Import canceled.",
        "游戏已退出，导入已取消。" => "The game exited. Import canceled.",
        "请先停在官服原生登录页，然后点读取干员。" => {
            "Stay on the official login screen, then select Read operators."
        }
        "请切换到官服并进入大厅，再读取录像。" => {
            "Switch to the official server and enter the lobby before reading the replay."
        }
        "同类导入仍在等待，请稍后重试。" => {
            "Another import of this type is pending. Try again later."
        }
        "客户端切换了服务器，已取消。" => "The client switched servers. Import canceled.",
        "这次官服响应没有录像，请选择已有记录的关卡。" => {
            "The official server returned no replay. Select a stage with an existing record."
        }
        "官服没有成功返回录像。" => "The official server failed to return the replay.",
        "导入数据超过大小上限。" => "The import exceeds the size limit.",
        "此版本客户端的读取接口未通过验证，未导入。" => {
            "The read interface for this client version failed verification. Nothing was imported."
        }
        "等待官方客户端返回数据超时。" => "Timed out waiting for data from the official client.",
        "客户端未准备好。请确认安装的客户端桥支持官服导入。" => {
            "The client is not ready. Check that the installed bridge supports imports from the official server."
        }
        "请在游戏的官服登录页使用其提供的密码、扫码或短信验证码方式登录，直到进入大厅。" => {
            "On the official login screen, sign in with a password, QR code or SMS code and enter the lobby."
        }
        "请在已登录的官服客户端打开一次有代理记录的关卡录像。不会上传或保存新的官服录像。" => {
            "In the signed-in official client, open a stage replay with an existing Auto-Deploy record. No new replay will be uploaded or saved to the official server."
        }
        "未收到可用的官方数据，没有生成导入文件。" => {
            "No usable official server data was received. No import file was created."
        }
        "等待时长应为 15 到 300 秒。" => "Set the timeout to 15–300 seconds.",
        "请仅运行所选目录的官服客户端。" => {
            "Run only the official client from the selected folder."
        }
        "未找到本机动态频道导入器" => "Local channel importer not found.",
        "需要安装 PowerShell 7 才能导入客户端已加载的动态" => {
            "Install PowerShell 7 to import posts loaded by the game client."
        }
        "未能导入完整公开动态。请确认本机游戏已正常加载频道；原有目录不变。" => {
            "Could not import all public posts. Check that the game loaded the channel on this PC. The original folder is unchanged."
        }
        "导入的动态清单格式无效" => "The imported post manifest has an invalid format.",

        "先退出游戏，再更新客户端桥。" => "Exit the game, then update the client bridge.",
        "请先启动官服 PC 客户端。" => "Launch the official PC client first.",
        "无法核对当前官服进程。" => "Could not verify the running official client.",
        "客户端未连接。" => "Client disconnected.",
        "请以管理员身份打开 DoctorateNext。" => "Run DoctorateNext as administrator.",
        "客户端连接超时，请重试。" => "The client connection timed out. Try again.",
        "请开启网络监控插件（默认设置）。" => {
            "Enable the network monitor plugin. It is on by default."
        }
        "已有抓包任务，请等待结束。" => "A capture is in progress. Wait for it to finish.",
        "当前客户端不支持实时抓包。" => "This client does not support live capture.",
        "无法开始抓包，请重试。" => "Could not start the capture. Try again.",
        "抓包已停止，请重新开始。" => "Capture stopped. Start it again.",
        "仅支持明确选择的普通本地日志文件" => "Select a regular log file on this PC.",
        "日志不可读或超过 32 MiB" => "The log is unreadable or exceeds 32 MiB.",
        "没有可导入的记录。" => "No records available to import.",
        "报告目录不在本仓库中。" => "The reports folder is outside this repository.",
        "报告目录不是仓库内受控普通目录" => {
            "The reports folder must be a regular, managed folder in this repository."
        }
        "报告会话目录无效" => "Invalid report session folder.",
        "报告会话目录失效" => "The report session folder is no longer valid.",
        "拒绝替换非普通导出文件" => "Only regular export files can be replaced.",
        "单条记录超过导出上限" => "A record exceeds the export size limit.",
        "导出文件已在外部发生变化" => "Another program changed the export file.",
        "无法获取本机安全凭据窗口的父窗口" => {
            "Could not locate the parent window for the Windows credentials dialog."
        }
        "凭据格式无效" => "Invalid credential format.",
        "无法打开 Windows 安全凭据窗口" => "Could not open the Windows credentials dialog.",
        "未能从 Windows 安全窗口读取凭据" => {
            "Could not read credentials from the Windows security dialog."
        }
        "请输入正确的手机号及密码" => "Enter a valid phone number and password.",
        "此平台不提供 Windows 安全凭据窗口，请使用官方客户端登录后导入存档 JSON" => {
            "The Windows credentials dialog is unavailable on this platform. Sign in with the official client and import the save JSON."
        }
        "请先构建或更新本地服务与 data-package 工具" => {
            "Build or update the local server and data-package tool first."
        }
        "无法启动本机导入工具" => "Could not start the local import tool.",
        "本机导入工具缺少匿名输入管道" => {
            "The local import tool is missing its anonymous input pipe."
        }
        "本机导入工具未能读取请求，请检查版本" => {
            "The local import tool could not read the request. Check the tool version."
        }
        "本机导入工具回执无效" => "Invalid response from the local import tool.",
        "官服快照来源无效" => "Invalid official server snapshot source.",
        "导入回执缺少有效来源信息" => "The import response lacks valid source information.",
        "缺少预览凭据" => "Missing preview token.",
        "未收到本机导入工具回执" => "The local import tool did not respond.",
        "本机导入工具未完成请求，请检查工具版本或资源" => {
            "The local import tool did not complete the request. Check the tool version and resources."
        }
        "导入快照超过本机存档大小限制" => {
            "The imported snapshot exceeds the local save size limit."
        }
        "手机号或密码格式无效" => "The phone number or password format is invalid.",
        "无法读取官方版本，请检查网络后重试" => {
            "Could not read the official server version. Check your connection and try again."
        }
        "官服登录未完成。请检查密码；如需验证码、设备或身份验证，请使用官方客户端完成，之后再手动重试。不会自动绕过验证。" => {
            "Official login failed. Check your password. Complete any code, device or identity verification in the official client, then retry manually. Verification will not be bypassed."
        }
        "官服未返回 UID 一致的有效账号快照；未导入任何本地数据" => {
            "The official server did not return a valid account snapshot with the matching UID. Nothing was imported locally."
        }
        "官服快照超过现有 8 MiB 导入限制；未导入任何本地数据" => {
            "The official snapshot exceeds the 8 MiB limit. Nothing was imported locally."
        }
        "官服登录工具没有返回可用快照" => {
            "The official login tool did not return a usable snapshot."
        }
        "官服账号快照或版本不一致" => "The official account snapshot or version does not match.",
        "本机资源版本与本次官服快照不一致，请重新读取" => {
            "The local resources do not match the official snapshot version. Read the snapshot again."
        }
        "官服导入回执与本次来源或目标不符，请刷新核对" => {
            "The import confirmation does not match the source or destination. Refresh to verify."
        }
        "未获得有效的存档差异预览" => "Could not preview the save changes.",
        "新档内容与预览不同，未写入" => {
            "The new save differs from the preview. Nothing was written."
        }

        "请选择本机磁盘的绝对路径。" => "Choose an absolute path on a local drive.",
        "路径不存在或不可读" => "The path does not exist or is unreadable.",
        "路径实际指向网络目录或不可用磁盘。" => {
            "The path points to a network folder or unavailable drive."
        }
        "文件超过读取上限" => "The file exceeds the read size limit.",
        "JSON 文件无效" => "Invalid JSON file.",
        "清单路径异常" => "Invalid manifest path.",
        "清单目录指向其他位置" => "The manifest folder points elsewhere.",
        "清单锁路径异常" => "Invalid manifest lock path.",
        "清单超过大小上限" => "The manifest exceeds the size limit.",
        "其他窗口正在修改清单" => "Another window is updating the manifest.",
        "存档编号或模板无效" => "Invalid save ID or template.",
        "存档官服来源信息无效" => "Invalid official server source information for this save.",
        "存档库修订超限" => "The save library has reached its revision limit.",
        "恢复副本缺少有效的内容包指纹" => {
            "The restored copy is missing a valid content pack fingerprint."
        }
        "官服来源无效" => "Invalid official server source.",
        "官服导入槽信息无效" => "Invalid save slot information for the official server import.",
        "存档库已达到 128 个条目" => "The save library has reached its 128-entry limit.",
        "请输入 1–32 个字符的存档名" => "Enter a save name of 1–32 characters.",
        "当前存档不在列表中" => "The current save is missing from the list.",
        "该存档不在列表中" => "This save is missing from the list.",
        "存档目录已存在，未覆盖" => "The save folder already exists. Nothing was overwritten.",
        "存档编号已存在" => "This save ID is already in use.",
        "没有已保存的新官服导入档" => "No new save is available from the official server import.",
        "新档编号已占用" => "The new save ID is already in use.",
        "目标档已不在本机存档列表中" => "The target save is no longer in the local save list.",
        "目标档不是可更新的同账号普通存档" => {
            "Choose a regular save for the same account that supports updates."
        }
        "资源库目录异常" => "Invalid resource library folder.",
        "资源目录指向其他位置" => "The resource folder points elsewhere.",
        "资源清单指向其他位置" => "The resource manifest points elsewhere.",
        "内容包指纹无效" => "Invalid content pack fingerprint.",
        "内容包清单指向其他位置" => "The content pack manifest points elsewhere.",
        "表缺少摘要" => "A table checksum is missing.",
        "表摘要与发布不符" => "A table checksum does not match the release.",
        "资源版本无效" => "Invalid resource version.",
        "客户端版本无效" => "Invalid client version.",
        "资源库必须位于本机磁盘" => "The resource library must be on a local drive.",
        "资源不在本地库中" => "These resources are missing from the local library.",
        "此资源已有修复版，请选择修复版资源" => {
            "A corrected version of these resources is available. Select it to continue."
        }
        "该资源已移入回收区" => "These resources have been moved to the trash.",
        "发布缺少内容包" => "The release has no content pack.",
        "发布不包含完整内容包" => "The release contains an incomplete content pack.",
        "内容包指纹不符" => "Content pack fingerprint mismatch.",
        "热更清单与资源版本不符" => "The hot update manifest does not match the resource version.",
        "客户端或资源版本与发布不符" => {
            "The client or resource version does not match the release."
        }
        "资源库目录不存在或指向其他位置" => {
            "The resource library folder is missing or points elsewhere."
        }
        "不能将资源库导入游戏安装目录" => {
            "Choose a resource library location outside the game installation folder."
        }
        "请选择包含 gacha_table.json 的表结构目录" => {
            "Select a schema folder containing gacha_table.json."
        }
        "表结构路径无效" => "Invalid table schema path.",
        "无法读取打包结果" => "Could not read the packaging result.",
        "打包结果缺少发布 ID" => "The packaging result has no release ID.",
        "资源目录名称无效" => "Invalid resource folder name.",
        "发布文件过多" => "The release contains too many files.",
        "发布文件目录无效" => "Invalid destination folder for a release file.",
        "无法启动资源打包工具 data-package" => "Could not start the data-package tool.",
        "请核对游戏文件和表结构版本" => "Check the game files and schema version.",
        "打包结果与客户端版本不符，请重新检测" => {
            "The package does not match the client version. Scan again."
        }
        "请选择以 64 位 SHA-256 命名、包含 release.json 的完整发布目录" => {
            "Select a complete release folder named with its 64-character SHA-256 hash and containing release.json."
        }
        "资源库位置已变化，请重新选择" => "The resource library moved. Select it again.",

        "请先选择存档" => "Select a save first.",
        "请选择可用资源（同版本多份未确认时不会任意选取）" => {
            "Select available resources. If several copies share a version, choose one explicitly."
        }
        "存档选择已变化，请刷新后再启动" => "The selected save changed. Refresh before starting.",
        "资源选择已变化，请刷新后再启动" => {
            "The selected resources changed. Refresh before starting."
        }
        "已选资源已失效" => "The selected resources are no longer available.",
        "请选择与当前客户端版本匹配的资源" => {
            "Select resources matching the current client version."
        }
        "运行中的服务使用其他存档或资源，请使用服务页「应用所选资源并重启」或停止原实例" => {
            "The server is using a different save or resources. Select Apply and restart on the Server page, or stop the current instance."
        }
        "确认的资源已经不可用，请刷新" => {
            "The confirmed resources are no longer available. Refresh the list."
        }
        "此资源已有修复版，请刷新后选择" => {
            "A corrected version is available. Refresh and select it."
        }
        "运行中的资源不在当前库中" => "The active resources are missing from this library.",
        "资源或存档选择已经变化，请刷新后重新确认" => {
            "The selected resources or save changed. Refresh and confirm again."
        }
        "缺少备份编号" => "Missing backup ID.",
        "缺少内容包指纹" => "Missing content pack fingerprint.",
        "存档目录被重定向" => "The save folder was redirected.",
        "启动记录目录被重定向" => "The launch history folder was redirected.",
        "当前资源发布已有同源原生类型修正版，不能继续启动旧版" => {
            "A corrected release with native types is available from the same source. Switch to it before starting the server."
        }
        "官服新档只能使用独立的普通候选槽" => {
            "A new official server import requires a separate temporary slot for a regular save."
        }
        "测试账号存档路径异常" => "Invalid test account save path.",
        "启动本机服务失败" => "Could not start the local server.",
        "存档不在当前列表中" => "The save is missing from the current list.",
        "资源版本不在当前资源库中" => "This resource version is missing from the current library.",
        "恢复副本只能使用原内容包启动" => "The restored copy requires its original content pack.",
        "请使用两个不同的 1024–65535 端口" => "Choose two different ports from 1024 to 65535.",
        "导入候选目录已存在数据，未覆盖" => {
            "The temporary import folder already contains data. Nothing was overwritten."
        }
        "找不到原存档数据库" => "The original save database was not found.",
        "启动超时，未能确认停服，请查看服务日志" => {
            "Startup timed out. The server may still be running. Check the server log."
        }
        "没有桌面托管记录" => "No record of a launcher-managed server was found.",
        "托管凭据位置已变化" => "The server management credentials have moved.",
        "请选择本机托管服务" => "Select a managed local server.",
        "非托管服务需要输入管理令牌" => "Enter an admin token for an unmanaged server.",
        "实例已变化或正在停服，请刷新" => {
            "The server instance changed or is stopping. Refresh the page."
        }
        "仅能停止本机桌面托管的服务" => {
            "Only local servers managed by this launcher can be stopped here."
        }
        "未收到正常停服回执，请检查服务日志" => {
            "A clean shutdown was not confirmed. Check the server log."
        }
        "停服请求已发送，等待保存回执超时" => {
            "Shutdown requested. Timed out waiting for save confirmation."
        }
        "本地存档目录已重定向" => "The local save folder was redirected.",
        "候选槽目录不符合清理范围" => {
            "The temporary save slot folder is outside the permitted cleanup path."
        }
        "候选槽锁位置异常" => "Invalid lock file location for the temporary save slot.",
        "候选服务仍在运行" => "The temporary server is still running.",
        "候选服务仍持有存档" => "The temporary server still holds the save lock.",
        "无法清理未登记的候选槽" => "Could not remove the unregistered temporary save slot.",
        "新档目录已存在，未覆盖" => "The new save folder already exists. Nothing was overwritten.",
        "候选服务未确认正常停服，未登记新档" => {
            "The temporary server did not confirm a clean shutdown. The new save was not added."
        }

        "本机服务暂无可用的基建快照。" => "The local server has no base snapshot available yet.",
        "本窗口启动的服务尚未就绪，不会查询其他实例。" => {
            "The server started by this window is not ready. No other instance will be queried."
        }
        "待游戏下次同步时刷新" => "Changes will appear at the next game sync.",
        "游戏已发起同步" => "Game sync started.",
        "本机未连接该角色" => "This player is not connected locally.",
        "未确认即时同步，请检查客户端桥或在游戏内进行一次联网操作" => {
            "Immediate sync was not confirmed. Check the client bridge or perform an online action in the game."
        }
        "本窗口的服务已停止。" => "The server started by this window has stopped.",
        "请求期间服务已停止。" => "The server stopped during the request.",
        "无效的玩家详情。" => "Invalid player details.",
        "干员列表格式无效。" => "Invalid operator roster format.",
        "管理凭据路径无效。" => "Invalid admin credential path.",
        "管理凭据格式不正确。" => "Invalid admin credential format.",
        "内容包指纹无效，没有写入。" => "Invalid content pack fingerprint. Nothing was written.",
        "分页游标无效。" => "Invalid pagination cursor.",
        "当前查询不使用标识参数。" => "This query does not accept an ID.",
        "未知管理查询。" => "Unknown admin query.",
        "备份列表回执无效。" => "Invalid response to the backup list request.",
        "未知好友操作。" => "Unknown friend action.",
        "好友操作回执格式异常。" => "Unexpected response format for the friend action.",
        "请求格式无效。" => "Invalid request format.",
        "卫戍协议存档回执不符。" => {
            "The Stronghold Protocol save response does not match the request."
        }
        "管理查询没有返回有效结果。" => "The admin query returned no valid result.",
        "服务与预览使用的资源版本不一致，没有写入。请切回原版本并刷新。" => {
            "The server and preview use different resource versions. Nothing was written. Switch back to the original version and refresh."
        }
        "玩家状态未返回或与当前存档不符，请刷新核对。" => {
            "Player state is missing or does not match this save. Refresh to verify."
        }
        "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。" => {
            "The final write was not confirmed. Refresh to verify the result. Do not submit again."
        }
        "请输入有效的 UID。" => "Enter a valid UID.",
        "请输入有效的房间号或 UID。" => "Enter a valid room ID or UID.",
        "玩家 UID 无效。" => "Invalid player UID.",
        "好友 UID 无效。" => "Invalid friend UID.",
        "备注过长。" => "The note is too long.",
        "当前房间不支持此操作。" => "This room does not support that action.",
        "本机服务不允许写入当前存档。" => "The local server does not allow changes to this save.",
        "操作未生效。请核对房间状态、前置条件、建材、电力、进驻及待收取产物。" => {
            "No changes took effect. Check room status, prerequisites, materials, power, assigned operators and uncollected products."
        }
        "没有收到写入确认，请先刷新核对再重试。" => {
            "The write was not confirmed. Refresh and verify the result before retrying."
        }
        "未收到保存确认，请先刷新核对。" => "The save was not confirmed. Refresh to verify.",
        "字段或数值无效，没有写入。" => "Invalid field or value. Nothing was written.",
        "当前服务不允许写入存档。" => "This server does not allow changes to saves.",
        "赛季或原值已变化，或仍有未结束的对局。请刷新后再试。" => {
            "The season or original value changed, or a match is still in progress. Refresh and try again."
        }
        "备份回执异常，请刷新列表确认" => "Unexpected backup response. Refresh the list to verify.",
        "备份 ID 无效。" => "Invalid backup ID.",
        "未知存档操作。" => "Unknown save action.",
        "缺少有效的恢复预览。" => "A valid restore preview is required.",
        "备份回执与目标不符，请刷新核对。" => {
            "The backup confirmation does not match the target. Refresh to verify."
        }
        "存档操作已完成，暂时无法刷新备份列表。" => {
            "The save operation completed. The backup list could not be refreshed."
        }
        "未确认生成新的备份。" => "A new backup was not confirmed.",
        "请选择本机磁盘上的存档 JSON。" => "Select a save JSON file on a local drive.",
        "请选择本机不超过 8 MiB 的存档 JSON。" => "Select a local save JSON file up to 8 MiB.",
        "存档为空，请重新选择。" => "The save is empty. Select another file.",
        "源存档已改变，请重新预览。" => "The source save changed. Preview it again.",
        "导入回执与目标不符，请刷新核对。" => {
            "The import confirmation does not match the target. Refresh to verify."
        }
        "录像标识无效。" => "Invalid replay ID.",
        "录像回执不匹配。" => "The replay response does not match the request.",
        "提取工具的关卡或回执状态不匹配" => {
            "The extraction tool returned an unexpected stage or status."
        }
        "服务端没有返回可用的录像" => "The server did not return a usable replay.",
        "无法写入录像" => "Could not write the replay.",
        "录像提取失败。" => "Replay extraction failed.",
        "不能确认本机服务版本，请刷新。" => {
            "Could not verify the local server version. Refresh the page."
        }
        "未能确认操作记录，请刷新。" => "Could not verify the action record. Refresh the page.",
        "提交缺少完整的原编队或目标编队。" => {
            "The request must include both the full original squad and the full target squad."
        }
        "编队回执结构不正确。" => "Invalid squad response format.",
        "编队或请求标识无效。" => "Invalid squad or request ID.",
        "编队操作标识或内容包无效。" => "Invalid squad action ID or content pack.",
        "编队操作必须为提交或只读核对之一。" => {
            "Choose either submission or read-only verification for the squad action."
        }
        "未找到可读的编队成员。" => "No readable squad members found.",

        "需要同类型的 Windows 桌面包" => "Select the same type of Windows desktop package.",
        "缺少桌面组件" => "Missing desktop components.",
        "缺少发行版本" => "Missing release version.",
        "缺少源码版本" => "Missing source revision.",
        "版本、平台或组件数量不符" => "The version, platform or component count does not match.",
        "校验单格式错误" => "Invalid checksum list format.",
        "无效的 ZIP 名称" => "Invalid ZIP filename.",
        "清单过大" => "The manifest is too large.",
        "文件长度不符" => "File size mismatch.",
        "缺少上级目录" => "Missing parent folder.",
        "无法定位安装目录" => "Could not locate the installation folder.",
        "无效的升级操作" => "Invalid update action.",
        "缺少平台信息" => "Missing platform information.",
        "请选本机桌面 ZIP" => "Select a local desktop ZIP package.",
        "请将同一发行页的 SHA256SUMS.txt 放在 ZIP 旁并保留原文件名" => {
            "Place SHA256SUMS.txt from the same release next to the ZIP. Keep the original filenames."
        }
        "不支持的桌面文件清单版本，请使用新版完整安装包" => {
            "Unsupported desktop manifest version. Use the latest full installation package."
        }
        "待切换版本的校验单已变化" => "The checksum list for the pending version has changed.",
        "包内校验单不完整" => "The package checksum list is incomplete.",
        "压缩包过大" => "The archive is too large.",
        "压缩包与校验单或预览不符" => "The archive does not match the checksums or preview.",
        "桌面包文件数量不符" => "The desktop package contains an unexpected number of files.",
        "解压体积过大" => "The extracted files exceed the size limit.",
        "需要新版桌面文件清单" => "A newer desktop manifest is required.",
        "文件复制校验失败" => "The copied file failed verification.",
        "新版桌面在打开窗口前退出" => "The new launcher exited before opening a window.",
        "启动器仍在运行" => "The launcher is still running.",
        "请正常退出游戏、服务端和其他桌面窗口后再打开。" => {
            "Close the game, server and other launcher windows normally before reopening."
        }
        "上次升级中断，已核验并恢复原程序。请重新打开。" => {
            "The previous update was interrupted. The original program was verified and restored. Reopen the launcher."
        }
        "新版仍在运行，尚未确认窗口。若无法显示，正常退出后按住 Shift 双击原入口退回。" => {
            "The new version is running, but its window has not been confirmed. If it does not appear, exit normally, then hold Shift and double-click the original shortcut to roll back."
        }
        "升级仅适用于解压的本机桌面包" => "Updates require a desktop package extracted on this PC.",
        "另一项升级操作仍在进行" => "Another update is in progress.",
        "请从原入口重新打开以恢复中断的升级" => {
            "Reopen the launcher from the original shortcut to recover the interrupted update."
        }
        "已取消，下次仍使用当前版本。" => {
            "Canceled. The current version will be used at the next launch."
        }
        "已有待切换版本，请先取消" => "Another version is already pending. Cancel it first.",
        "旧版已变化，请重新核对" => "The previous version has changed. Verify it again.",
        "已是当前版本，无需升级" => "This version is already installed.",
        "完整校验通过。退出桌面后双击原入口切换，存档和配置不移动。" => {
            "All checks passed. Exit the launcher and double-click the original shortcut to switch versions. Saves and settings stay in place."
        }
        "请核对程序版本和指纹。" => "Verify the program version and fingerprint.",
        "无法识别工具类型" => "Unrecognized tool type.",
        "版本目录无效" => "Invalid version folder.",
        "构建选择记录与组件不匹配" => "The selected build record does not match the component.",
        "构建指纹无效" => "Invalid build fingerprint.",
        "归档版本 ID 无效。" => "Invalid archived version ID.",
        "归档清单无效" => "Invalid archive manifest.",
        "归档清单与所选构建不匹配" => "The archive manifest does not match the selected build.",
        "归档包含不受支持的文件。" => "The archive contains unsupported files.",
        "归档版本指纹不匹配。" => "The archived version fingerprint does not match.",
        "归档时构建产物已变化。" => "The build output changed during archiving.",
        "未知版本操作" => "Unknown version management action.",
        "缺少此版本所需的本机工具；请先完整构建。" => {
            "Required local tools are missing. Run a full build first."
        }
        "构建产物已变化，请刷新后重试。" => "Build output changed. Refresh and try again.",
        "当前版本已变化。请刷新后重新确认。" => {
            "The current version changed. Refresh and confirm again."
        }
        "默认构建不完整，无法恢复。" => "The default build is incomplete and cannot be restored.",
        "所选归档缺失或无效" => "The selected archive is missing or invalid.",
        "此组件不可独立切换。服务端和资源打包器应一起切换。" => {
            "Switch the server and resource packager together. They cannot be switched individually."
        }
        "另一个版本管理操作正在运行，请稍后重试。" => {
            "Another version management task is running. Try again later."
        }
        "请从完整源码目录构建服务与工具。" => {
            "Build the server and tools from a complete source tree."
        }
        "无法启动 Cargo，请检查开发工具链" => {
            "Could not start Cargo. Check your development toolchain."
        }
        "无法读取 Cargo 输出" => "Could not read Cargo output.",
        "构建失败，请查看本次构建日志。" => "Build failed. Check the build log.",
        _ => return None,
    })
}
