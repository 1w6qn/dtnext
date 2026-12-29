use super::*;

#[derive(Parser)]
#[command(
    name = "il2cpp-bridge",
    version,
    about = "DoctorateNext · Relay IL2CPP 运行时桥客户端，可读写游戏字段、调用托管方法（需要先加载桥库）"
)]
pub(super) struct Cli {
    /// Windows 命名管道名或回环 TCP 端点，例如 tcp://127.0.0.1:18791（Android 经 adb forward；令牌从 DTNEXT_BRIDGE_TOKEN 读取）。
    #[arg(long, global = true, default_value = DEFAULT_PIPE)]
    pub(super) pipe: String,

    /// 只打印响应里的 data 字段（脚本里好用）。
    #[arg(long, global = true)]
    pub(super) quiet: bool,

    #[command(subcommand)]
    pub(super) command: Command,
}

#[derive(Subcommand)]
pub(super) enum Command {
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
pub(super) enum ClientSolverAction {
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
pub(super) enum SafeNetworkCommand {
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
pub(super) enum NetworkCommand {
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
