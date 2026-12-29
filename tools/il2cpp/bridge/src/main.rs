use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use il2cpp_bridge::pipe::exchange_json;
#[cfg(target_os = "android")]
use il2cpp_bridge::pipe::DEFAULT_ANDROID_ENDPOINT as DEFAULT_PIPE;
#[cfg(not(target_os = "android"))]
use il2cpp_bridge::DEFAULT_PIPE;

#[derive(Parser)]
#[command(
    name = "il2cpp-bridge",
    version,
    about = "DoctorateNext · Relay IL2CPP 运行时桥客户端，可读写游戏字段、调用托管方法（需要先加载桥库）"
)]
struct Cli {
    /// Windows 命名管道名或回环 TCP 端点，例如 tcp://127.0.0.1:18791（Android 经 adb forward；令牌从 DTNEXT_BRIDGE_TOKEN 读取）。
    #[arg(long, global = true, default_value = DEFAULT_PIPE)]
    pipe: String,

    /// 只打印响应里的 data 字段（脚本里好用）。
    #[arg(long, global = true)]
    quiet: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// MCP stdio 服务：结构化状态、插件、UI 与完整 IL2CPP 工具。
    Mcp {
        /// 只列出 MCP 工具目录，不连接游戏。
        #[arg(long)]
        list_tools: bool,
    },
    /// 操作真实客户端的本机演习求解探针。
    ClientSolver {
        /// 拒绝向不同 PID 的游戏进程执行请求。
        #[arg(long)]
        expected_pid: Option<u32>,
        #[command(subcommand)]
        action: ClientSolverAction,
    },
    /// 检查桥是否在线。
    Ping,
    /// 宿主信息（GameAssembly 基址、API 数量、请求数）。
    Info,
    /// 按命名空间 + 类型名查类。
    FindClass {
        #[arg(long, default_value = "")]
        namespace: String,
        #[arg(long)]
        name: String,
        /// 程序集/镜像名（如 `Assembly-CSharp`，可省略）。
        #[arg(long)]
        image: Option<String>,
    },
    /// 枚举类的字段（名字、偏移、是否静态、类型）。
    Fields {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
    },
    /// 查单个字段。
    FindField {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        field: String,
    },
    /// 读字段（`--object` 缺省时读静态字段）。
    ReadField {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        field: String,
        #[arg(long, value_parser = parse_ptr)]
        object: Option<u64>,
    },
    /// 写字段（`--hex` 是十六进制字节；`--object` 缺省时写静态字段）。
    WriteField {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        field: String,
        #[arg(long, value_parser = parse_ptr)]
        object: Option<u64>,
        #[arg(long)]
        hex: String,
    },
    /// 找方法（按名字 + 参数个数）。
    FindMethod {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        method: String,
        #[arg(long, default_value_t = 0)]
        argc: i32,
    },
    /// 调用方法。`--arg` 传 JSON 字面量，可重复；也支持 `--args-json '[1,"x"]'`。
    Invoke {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        method: String,
        #[arg(long, default_value_t = 0)]
        argc: i32,
        /// 实例对象指针（缺省 = 静态方法）。
        #[arg(long, value_parser = parse_ptr)]
        object: Option<u64>,
        /// 单个参数 JSON（如 `7`、`"文本"`、`{"r4":1.5}`），可重复。
        #[arg(long = "arg")]
        args: Vec<String>,
        /// 参数数组 JSON（如 `[1, "x"]`）。
        #[arg(long)]
        args_json: Option<String>,
    },
    /// 读 System.String 的文本。
    ReadString {
        #[arg(long, value_parser = parse_ptr)]
        object: u64,
    },
    /// 新建一个类实例（`il2cpp_object_new`），返回对象指针。
    ObjectNew {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
    },
    /// 新建一个 `System.String`，返回字符串对象指针。
    StringNew {
        /// 文本内容。
        text: String,
    },
    /// 把 0 参数、返回引用类型的方法入口替换成「返回固定字符串」的桩。
    HookMethod {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        method: String,
        #[arg(long, default_value_t = 0)]
        argc: i32,
        /// 被 hook 后方法固定返回的字符串。
        #[arg(long)]
        text: String,
        /// 先调用原方法（搬移入口指令建跳板）：原方法返回非空就原样返回，
        /// 否则返回 `--text`。入口指令无法搬移时会报错。
        #[arg(long)]
        call_original: bool,
    },
    /// 恢复被 `hook-method` 覆盖的方法入口。
    UnhookMethod {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        method: String,
        #[arg(long, default_value_t = 0)]
        argc: i32,
    },
    /// 在实例方法上装 trace hook，只捕获它的 `this` 指针（找没有静态引用的单例对象，如 PlayerData）。
    HookCapture {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long)]
        method: String,
        #[arg(long, default_value_t = 0)]
        argc: i32,
        /// 只捕获、不执行原方法（仅测试/独立宿主用；游戏里不要开）。
        #[arg(long)]
        skip_original: bool,
    },
    /// 查看 `hook-capture` 最近捕获到的实例指针。
    Captured,
    /// 读一个对象的全部字段（标量值、字符串文本、引用指针），适合整体看 PlayerData。
    ReadObject {
        #[arg(long, value_parser = parse_ptr)]
        class: u64,
        #[arg(long, value_parser = parse_ptr)]
        object: u64,
    },
    /// 启用「战斗内敌方血量」Lua 插件（`enemy-hp`；启用后战斗里给敌方
    /// 单位补「当前/上限」血量文本，参考 DoctorateTs `reference/main.ts`）。
    EnemyHp,
    /// 停用敌方血量扫描（保留已补充的血量文本）。
    EnemyHpUninstall,
    /// 动态注入 Lua：把源码送进游戏自己的 xLua 状态（hook `XLua.LuaEnv.Tick`，
    /// 下一帧在游戏主线程执行）。需要游戏已初始化 Lua。
    LuaEval {
        /// 内联 Lua 源码。
        #[arg(long)]
        code: Option<String>,
        /// 从文件读 Lua 源码（优先于 `--code`）。
        #[arg(long)]
        file: Option<std::path::PathBuf>,
        /// chunk 名（报错定位用）。
        #[arg(long)]
        chunk: Option<String>,
        /// 在调用线程立即执行（独立宿主调试用；游戏里不要用）。
        #[arg(long)]
        now: bool,
        /// `--now` 模式下的 LuaEnv 对象指针。
        #[arg(long, value_parser = parse_ptr)]
        object: Option<u64>,
    },
    /// 查看 Lua 注入状态（hook 地址、LuaEnv、lua_State、执行统计）。
    LuaStatus,
    /// 卸载 Lua 注入 hook 并清空队列（不销毁游戏自己的 Lua 状态）。
    LuaUninstall,
    /// 游戏内叠加层状态（UGUI 日志 HUD；F8 显示/隐藏、拖标题栏移动）。
    Overlay,
    /// 让游戏内叠加层显示/隐藏（等价按 F8）。
    OverlayToggle,
    /// 清空游戏内叠加层的日志。
    OverlayClear,
    /// 列出当前同时生效的 trace hook（unity-log / enemy-hp / lua / capture-this…）。
    TraceHooks,
    /// 摘掉全部 trace hook（恢复所有被覆盖的方法入口字节）。
    TraceUnhookAll,
    /// 列出已加载的插件（内置 + 动态）。
    Plugins,
    /// 在 Lua 主线程重载内置插件，或安装显式指定的本机 Lua 包目录。
    PluginReload {
        id: String,
        /// 用显式指定的可信 main.lua 替换内置入口，辅助模块保持不变。
        #[arg(long, conflicts_with_all = ["package", "installed"])]
        entry: Option<std::path::PathBuf>,
        #[arg(long)]
        package: Option<std::path::PathBuf>,
        /// 从指定本机仓库读取已安装包，显式加载到游戏。
        #[arg(long, conflicts_with = "package")]
        installed: Option<std::path::PathBuf>,
    },
    /// 输出内置配置规范，或离线校验并输出规范化后的配置（不改原文件）。
    PluginConfig {
        #[arg(long, conflicts_with = "check")]
        defaults: bool,
        #[arg(long)]
        check: Option<std::path::PathBuf>,
    },
    /// 离线校验本机 Lua 包格式和文件，不连接游戏、不执行 Lua。
    PluginCheck { package: std::path::PathBuf },
    /// 卸载经 plugin-reload 加入的本地 Lua 插件。
    PluginUnload { id: String },
    /// 发布、查询或管理本机已安装的仓库插件（不连接游戏）。
    PluginRepo {
        #[command(subcommand)]
        action: il2cpp_bridge::plugin::repository::Command,
    },
    /// 显式同步经固定公钥验证的服务器声明式插件。
    PluginSync {
        #[arg(long)]
        server: String,
        #[arg(long)]
        public_key: std::path::PathBuf,
    },
    /// 生成签名专用的私钥和供双方配置的公钥。
    PluginKeygen {
        #[arg(long)]
        private_key: std::path::PathBuf,
        #[arg(long)]
        public_key: std::path::PathBuf,
    },
    /// 离线签署声明式插件 JSON。输出路径必须尚不存在。
    PluginSign {
        #[arg(long)]
        input: std::path::PathBuf,
        #[arg(long)]
        private_key: std::path::PathBuf,
        #[arg(long)]
        output: std::path::PathBuf,
    },
    /// 客户端网络监控、请求详情与 HAR / JSON 导出。
    Network {
        #[command(subcommand)]
        action: NetworkCommand,
    },
    /// Explicit local-only safe observations; never starts or installs the adapter.
    SafeNetwork {
        #[arg(long)]
        expected_pid: u32,
        #[command(subcommand)]
        action: SafeNetworkCommand,
    },
    /// 读取插件事件（默认最近 100 条）。
    Events {
        #[arg(long)]
        limit: Option<u64>,
        /// 只返回 seq 大于它的新事件（增量拉取用）。
        #[arg(long)]
        since: Option<u64>,
        /// 按插件名过滤（如 unity-log）。
        #[arg(long = "plugin")]
        plugin: Option<String>,
        /// 按事件类型过滤（log / warning / error / status …）。
        #[arg(long)]
        kind: Option<String>,
    },
    /// 独立宿主：本地加载 GameAssembly.dll + il2cpp_init，然后服务管道（不需要游戏/注入）。
    Host {
        /// GameAssembly.dll 路径。
        #[arg(long, default_value = DEFAULT_GAME_DLL)]
        dll: std::path::PathBuf,
        /// 不直接服务，而是加载这个桥 DLL、由它的 `DllMain` 起服务线程
        /// （验证注入载体路径：DLL 里的 attach → serve 走的是同一套代码）。
        /// 管道名经环境变量 `DTNEXT_IL2CPP_PIPE` 传给 DLL。
        #[arg(long)]
        via_dll: Option<std::path::PathBuf>,
    },
    /// 直接发一行原始 JSON 请求。
    Raw {
        /// 请求 JSON（至少含 `op`）。
        json: String,
    },
}

#[derive(Subcommand)]
enum ClientSolverAction {
    /// 本机演习协议：组队和布置时从标准输入读取封存方案。
    Plan {
        #[arg(value_parser = ["apply", "check", "arm", "verify", "status", "stop"])]
        step: String,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        attempt_id: String,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=4))]
        team: u8,
        #[arg(long, default_value = "4", value_parser = ["2", "4", "8", "16", "32"])]
        speed: String,
        #[arg(long, default_value_t = 9000, value_parser = clap::value_parser!(u32).range(60..=18000))]
        ticks: u32,
        #[arg(long)]
        skip_story: bool,
    },
    /// 进入演习前布置一次求解任务；不会自动进入关卡。
    Start {
        /// 服务器提供的准确关卡 ID。
        #[arg(long)]
        stage: String,
        /// 1 普通，2 突袭。
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=2))]
        difficulty: u8,
        #[arg(long, default_value_t = 9000, value_parser = clap::value_parser!(u32).range(60..=18000))]
        ticks: u32,
        /// 允许原生跳过已绑定演习中的可跳过剧情。
        #[arg(long)]
        skip_story: bool,
        /// 本机演习时钟倍率，独立复验沿用同一倍率。
        #[arg(long, default_value = "4", value_parser = ["2", "4", "8", "16", "32"])]
        speed: String,
    },
    /// 重新载入上一场演习，以原生录像复验结算。
    Verify,
    /// 读取探针状态及已在原生日志中确认的操作。
    Status,
    /// 停止提交后续操作。
    Stop,
}

#[derive(Subcommand)]
enum SafeNetworkCommand {
    Status,
    Start,
    List {
        #[arg(long)]
        session: u64,
        #[arg(long, default_value_t = 0)]
        since: u64,
        #[arg(long, default_value_t = 100)]
        limit: u64,
    },
    Stop {
        #[arg(long)]
        session: u64,
        #[arg(long, default_value_t = 0)]
        since: u64,
    },
}

#[derive(Subcommand)]
enum NetworkCommand {
    /// 启用网络插件（配置持久化，主线程异步安装）。
    Start,
    /// 停用网络插件并结束未完成记录。
    Stop,
    Status,
    List {
        #[arg(long, default_value_t = 30)]
        limit: u64,
        #[arg(long)]
        since: Option<u64>,
        #[arg(long)]
        filter: Option<String>,
    },
    Detail {
        seq: u64,
        /// 正文预览上限，完整正文请使用 export。
        #[arg(long, default_value_t = 65536, value_parser = clap::value_parser!(u64).range(..=65536))]
        preview_bytes: u64,
    },
    Clear,
    Export {
        #[arg(long, default_value = "har", value_parser = ["har", "json"])]
        format: String,
        /// 输出所在机器上的绝对目录，文件名由程序生成。
        #[arg(long, conflicts_with = "output")]
        directory: Option<String>,
        /// 输出所在机器上的绝对文件路径；不覆盖已有文件。
        #[arg(long, value_name = "PATH")]
        output: Option<String>,
    },
}

const DEFAULT_GAME_DLL: &str = r"D:\Game\Hypergryph Launcher\games\Arknights\GameAssembly.dll";

#[cfg(windows)]
fn host_command(
    pipe: &str,
    dll: &std::path::Path,
    via_dll: Option<&std::path::Path>,
) -> Result<()> {
    use std::io::Write;

    use il2cpp_bridge::windows::WinHost;
    use il2cpp_bridge::Bridge;

    let host = WinHost::load_and_init(dll)?;
    // 独立宿主没有 Unity 引擎：叠加层（UGUI）与引擎相关的 hook 要跳过，
    // 用环境变量告诉内置插件当前是 standalone 模式。
    std::env::set_var("DTNEXT_STANDALONE", "1");
    // 先 init 再起插件：unity-log 要用 il2cpp API 去 hook `Application.CallLogCallback`。
    let plugins = il2cpp_bridge::plugin::start_default();
    let info = il2cpp_bridge::Host::info(&host);

    if let Some(dylib) = via_dll {
        // 注入载体路径：宿主已经把 GameAssembly 加载好并 init 过，现在把桥 DLL
        // 装进来，让它的 DllMain 自己起线程 attach + serve。这是真实注入时会走的
        // 同一段代码，只是宿主换成了我们的独立进程。
        std::env::set_var("DTNEXT_IL2CPP_PIPE", pipe);
        WinHost::load_bridge_dll(dylib)?;
        println!(
            "独立 IL2CPP 宿主已就绪（经 DLL 注入：{}）：GameAssembly @ {:#x}，{} 个 API，{} 个插件，管道 {pipe}\nCtrl+C 结束",
            dylib.display(),
            info.game_assembly_base,
            info.api_count,
            plugins.plugin_list().len()
        );
        let _ = std::io::stdout().flush();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    println!(
        "独立 IL2CPP 宿主已就绪：GameAssembly @ {:#x}，{} 个 API，{} 个插件，管道 {pipe}\nCtrl+C 结束",
        info.game_assembly_base,
        info.api_count,
        plugins.plugin_list().len()
    );
    let _ = std::io::stdout().flush();
    il2cpp_bridge::pipe::serve(Bridge::new(host), pipe, u64::MAX)
}

#[cfg(not(windows))]
fn host_command(
    _pipe: &str,
    _dll: &std::path::Path,
    _via_dll: Option<&std::path::Path>,
) -> Result<()> {
    bail!("独立宿主只在 Windows 上实现")
}

fn parse_ptr(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let result = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)
    } else {
        text.parse::<u64>()
    };
    result.map_err(|_| format!("不是合法指针：{text}"))
}

fn main_inner() -> Result<()> {
    let cli = Cli::parse();
    if let Command::PluginRepo { action } = cli.command {
        return il2cpp_bridge::plugin::repository::run(action);
    }
    if let Command::Mcp { list_tools } = &cli.command {
        if *list_tools {
            println!(
                "{}",
                serde_json::to_string_pretty(&il2cpp_bridge::mcp::tool_catalog())?
            );
            return Ok(());
        }
        return il2cpp_bridge::mcp::serve_stdio(&cli.pipe);
    }
    if let Command::Host { dll, via_dll } = &cli.command {
        return host_command(&cli.pipe, dll, via_dll.as_deref());
    }
    if let Command::SafeNetwork {
        expected_pid,
        action,
    } = &cli.command
    {
        if !cfg!(windows) || cli.pipe != DEFAULT_PIPE || *expected_pid == 0 {
            bail!("safe observation requires the checked Windows local pipe")
        }
        let (name, args) = match action {
            SafeNetworkCommand::Status => ("safe-status", json!({})),
            SafeNetworkCommand::Start => ("safe-start", json!({})),
            SafeNetworkCommand::List {
                session,
                since,
                limit,
            } => (
                "safe-list",
                json!({"session":session,"since":since,"limit":limit}),
            ),
            SafeNetworkCommand::Stop { session, since } => {
                ("safe-stop", json!({"session":session,"since":since}))
            }
        };
        let req = json!({"op":"safe_network","name":name,"args":[args]});
        let response = il2cpp_bridge::pipe::exchange_safe_pid(&req.to_string(), *expected_pid)?;
        let value: Value = serde_json::from_str(&response)
            .map_err(|_| anyhow::anyhow!("invalid safe observation response"))?;
        if value["ok"] != true {
            bail!("safe observation unavailable, producer inactive or lease expired")
        }
        let mut page: dtnext_ops::official_observation::SafePage =
            serde_json::from_value(value["data"].clone()).map_err(|_| {
                anyhow::anyhow!("bridge lacks compatible safe observation capability")
            })?;
        if page.capability != dtnext_ops::official_observation::CAPABILITY {
            bail!("safe observation capability mismatch")
        }
        page.rows = page
            .rows
            .into_iter()
            .filter(|row| row.source == dtnext_ops::official_observation::Source::LiveOfficial)
            .filter_map(|row| row.checked())
            .collect();
        page.adapters
            .retain(|adapter| dtnext_ops::official_observation::supported_adapter(adapter));
        println!("{}", serde_json::to_string(&page)?);
        return Ok(());
    }
    if let Command::ClientSolver {
        action,
        expected_pid,
    } = &cli.command
    {
        let mut params = match action {
            ClientSolverAction::Plan {
                step,
                plan_id,
                attempt_id,
                team,
                speed,
                ticks,
                skip_story,
            } => {
                use sha2::{Digest, Sha256};
                use std::io::Read;
                if expected_pid.is_none()
                    || [plan_id, attempt_id]
                        .iter()
                        .any(|id| id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()))
                {
                    bail!("执行方案需要指定 PID、方案摘要和尝试标识");
                }
                let mut request =
                    json!({"action":step,"team":team,"planId":plan_id,"attemptId":attempt_id});
                if matches!(step.as_str(), "apply" | "check" | "arm") {
                    let mut raw = Vec::new();
                    std::io::stdin().take(262145).read_to_end(&mut raw)?;
                    if raw.len() > 262144 || format!("{:x}", Sha256::digest(&raw)) != *plan_id {
                        bail!("方案超过 256 KiB 或摘要不匹配");
                    }
                    let mut plan: Value = serde_json::from_slice(&raw)?;
                    if plan["format"] != "dtnext-practice-v1"
                        || !matches!(plan["difficulty"].as_u64(), Some(1 | 2))
                    {
                        bail!("只接受普通或突袭单人演习的封存方案");
                    }
                    plan["planId"] = json!(plan_id);
                    request["plan"] = plan;
                    request["ticks"] = json!(ticks);
                    request["speed"] = json!(speed.parse::<u8>()?);
                    request["skipStory"] = json!(skip_story);
                }
                request
            }
            ClientSolverAction::Start {
                stage,
                difficulty,
                ticks,
                skip_story,
                speed,
            } => {
                if stage.trim().is_empty()
                    || stage.len() > 128
                    || stage.chars().any(char::is_control)
                {
                    bail!("需要 1–128 字节的准确关卡 ID");
                }
                json!({"action":"start","stage":stage,"difficulty":difficulty,"ticks":ticks,"skipStory":skip_story,"speed":speed.parse::<u8>()?})
            }
            ClientSolverAction::Verify => json!({"action":"verify"}),
            ClientSolverAction::Status => json!({"action":"status"}),
            ClientSolverAction::Stop => json!({"action":"stop"}),
        };
        if let Some(pid) = expected_pid {
            params["expectedPid"] = json!(pid);
        }
        let result = il2cpp_bridge::mcp::client_solver_command(&cli.pipe, params)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    use il2cpp_bridge::plugin::{catalog, lua_package::Bundle};
    match &cli.command {
        Command::PluginConfig { defaults, check } => {
            let value = match check {
                Some(path) => il2cpp_bridge::plugin::config::check_file(path)?,
                None if *defaults => il2cpp_bridge::plugin::config::defaults(),
                None => il2cpp_bridge::plugin::config::describe_schema(),
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            return Ok(());
        }
        Command::PluginCheck { package } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&Bundle::load(package)?.info()?)?
            );
            return Ok(());
        }
        Command::PluginKeygen {
            private_key,
            public_key,
        } => return catalog::keygen(private_key, public_key),
        Command::PluginSign {
            input,
            private_key,
            output,
        } => return catalog::sign(input, private_key, output),
        _ => {}
    }
    let mut request = json!({ "id": 1u64 });
    let op = match &cli.command {
        Command::Ping => "ping",
        Command::Info => "info",
        Command::FindClass {
            namespace,
            name,
            image,
        } => {
            request["namespace"] = json!(namespace);
            request["name"] = json!(name);
            if let Some(image) = image {
                request["image"] = json!(image);
            }
            "find_class"
        }
        Command::Fields { class } => {
            request["class"] = json!(format!("{class:#x}"));
            "fields"
        }
        Command::FindField { class, field } => {
            request["class"] = json!(format!("{class:#x}"));
            request["field"] = json!(field);
            "find_field"
        }
        Command::ReadField {
            class,
            field,
            object,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["field"] = json!(field);
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            "read_field"
        }
        Command::WriteField {
            class,
            field,
            object,
            hex,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["field"] = json!(field);
            request["hex"] = json!(hex);
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            "write_field"
        }
        Command::FindMethod {
            class,
            method,
            argc,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            "find_method"
        }
        Command::Invoke {
            class,
            method,
            argc,
            object,
            args,
            args_json,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            let values: Vec<Value> = if let Some(text) = args_json {
                let parsed: Value = dtnext_json::from_str(text)
                    .map_err(|err| anyhow::anyhow!("--args JSON 解析失败：{err}"))?;
                parsed
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("--args 必须是 JSON 数组"))?
                    .clone()
            } else {
                args.iter()
                    .map(|text| {
                        dtnext_json::from_str(text)
                            .map_err(|err| anyhow::anyhow!("--arg {text} 不是合法 JSON：{err}"))
                    })
                    .collect::<Result<Vec<_>>>()?
            };
            request["args"] = json!(values);
            "invoke"
        }
        Command::ReadString { object } => {
            request["object"] = json!(format!("{object:#x}"));
            "read_string"
        }
        Command::ObjectNew { class } => {
            request["class"] = json!(format!("{class:#x}"));
            "object_new"
        }
        Command::StringNew { text } => {
            request["name"] = json!(text);
            "string_new"
        }
        Command::HookMethod {
            class,
            method,
            argc,
            text,
            call_original,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            request["name"] = json!(text);
            request["call_original"] = json!(call_original);
            "hook_method"
        }
        Command::UnhookMethod {
            class,
            method,
            argc,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            "unhook_method"
        }
        Command::HookCapture {
            class,
            method,
            argc,
            skip_original,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            request["call_original"] = json!(!skip_original);
            "hook_capture"
        }
        Command::Captured => "captured",
        Command::ReadObject { class, object } => {
            request["class"] = json!(format!("{class:#x}"));
            request["object"] = json!(format!("{object:#x}"));
            "read_object"
        }
        Command::EnemyHp => "enemy_hp",
        Command::EnemyHpUninstall => "enemy_hp_uninstall",
        Command::LuaEval {
            code,
            file,
            chunk,
            now,
            object,
        } => {
            let code = match (file, code) {
                (Some(path), _) => std::fs::read_to_string(&path)
                    .map_err(|err| anyhow::anyhow!("读 Lua 文件失败 {}：{err}", path.display()))?,
                (None, Some(code)) => code.clone(),
                (None, None) => bail!("lua-eval 需要 --code 或 --file"),
            };
            request["code"] = json!(code);
            if let Some(chunk) = chunk {
                request["chunk"] = json!(chunk);
            }
            if *now {
                request["now"] = json!(true);
            }
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            "lua_eval"
        }
        Command::LuaStatus => "lua_status",
        Command::LuaUninstall => "lua_uninstall",
        Command::Overlay => "overlay",
        Command::OverlayToggle => "overlay_toggle",
        Command::OverlayClear => "overlay_clear",
        Command::TraceHooks => "trace_hooks",
        Command::TraceUnhookAll => "trace_unhook_all",
        Command::Plugins => "plugins",
        Command::PluginReload {
            id,
            entry: Some(path),
            ..
        } => {
            // Keep source edits on the existing explicit, local Lua channel.
            request["code"] = json!(il2cpp_bridge::plugin::lua_package::builtin_entry(id, path)?);
            request["chunk"] = json!(format!("reload-entry:{id}"));
            "lua_eval"
        }
        Command::PluginReload {
            id,
            package,
            installed,
            ..
        } => {
            request["name"] = json!(id);
            if let Some(path) = package {
                let bundle = Bundle::load(path)?;
                bundle.check_id(id)?;
                request["args"] = json!([bundle]);
            } else if let Some(store) = installed {
                let bundle = il2cpp_bridge::plugin::repository::installed_bundle(store, id)?;
                request["args"] = json!([bundle]);
            }
            "plugin_reload"
        }
        Command::PluginUnload { id } => {
            request["name"] = json!(id);
            "plugin_unload"
        }
        Command::PluginSync { server, public_key } => {
            let (payload, pin) = catalog::fetch(server, public_key)?;
            request["args"] = json!([pin]);
            request["code"] = json!(payload);
            "plugin_sync"
        }
        Command::PluginRepo { .. }
        | Command::PluginConfig { .. }
        | Command::PluginCheck { .. }
        | Command::PluginKeygen { .. }
        | Command::PluginSign { .. } => unreachable!("offline plugin CLI"),
        Command::Network { action } => {
            let (name, payload) = match action {
                NetworkCommand::Start => ("start", json!({})),
                NetworkCommand::Stop => ("stop", json!({})),
                NetworkCommand::Status => ("status", json!({})),
                NetworkCommand::List {
                    limit,
                    since,
                    filter,
                } => ("list", json!({"limit":limit,"since":since,"filter":filter})),
                NetworkCommand::Detail { seq, preview_bytes } => {
                    ("detail", json!({"seq":seq,"previewBytes":preview_bytes}))
                }
                NetworkCommand::Clear => ("clear", json!({})),
                NetworkCommand::Export {
                    format,
                    directory,
                    output,
                } => (
                    "export",
                    json!({"format":format,"directory":directory,"path":output}),
                ),
            };
            request["name"] = json!(name);
            request["args"] = json!([payload]);
            "network"
        }
        Command::Events {
            limit,
            since,
            plugin,
            kind,
        } => {
            if let Some(limit) = limit {
                request["limit"] = json!(limit);
            }
            if let Some(since) = since {
                request["since"] = json!(since);
            }
            if let Some(plugin) = plugin {
                request["name"] = json!(plugin);
            }
            if let Some(kind) = kind {
                request["kind"] = json!(kind);
            }
            "events"
        }
        Command::Host { .. }
        | Command::Mcp { .. }
        | Command::ClientSolver { .. }
        | Command::SafeNetwork { .. } => {
            unreachable!("Host / MCP / 客户端求解在上面提前处理")
        }
        Command::Raw { json } => {
            let mut value: Value = dtnext_json::from_str(json)
                .map_err(|err| anyhow::anyhow!("请求不是合法 JSON：{err}"))?;
            if value.get("op").is_none() {
                bail!("请求缺少 op");
            }
            if value.get("id").is_none() {
                value["id"] = json!(1);
            }
            request = value;
            "raw"
        }
    };
    if op != "raw" {
        request["op"] = json!(op);
    }

    let line = serde_json::to_string(&request)?;
    let response = exchange_json(&cli.pipe, &line)?;
    let ok = response.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let output = if cli.quiet {
        response.get("data").cloned().unwrap_or(Value::Null)
    } else {
        response.clone()
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    if !ok {
        let message = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("未知错误");
        bail!("{message}");
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("il2cpp-bridge", main_inner)
}
