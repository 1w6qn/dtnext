use clap::Parser;
use dtnext_config::AssetPlatform;

fn history_platform(name: &str) -> Result<AssetPlatform, &'static str> {
    match name {
        "windows" => Ok(AssetPlatform::Windows),
        "android" => Ok(AssetPlatform::Android),
        "ios" => Ok(AssetPlatform::Ios),
        _ => Err("漫游平台可选 windows、android 或 ios"),
    }
}

#[derive(Debug, Parser)]
#[command(name = "dtnext", version, about = "DoctorateNext game server (M1)")]
#[command(group(clap::ArgGroup::new("snapshot_source").args(["inspect_save_snapshot", "export_save_replay"])))]
#[command(group(clap::ArgGroup::new("replay_source").args(["export_save_replay", "decode_save_replay"])))]
pub(super) struct Args {
    /// 桌面私有命令：只读已提交分区、创建备份或写入全新测试副本。不会覆盖任何已有档。
    #[arg(long, hide = true, exclusive = true)]
    pub(super) desktop_snapshot: Option<String>,
    /// Read a fresh-slot import preview from stdin without opening any player store.
    #[arg(long, exclusive = true)]
    pub(super) preview_player_import: Option<std::path::PathBuf>,
    /// 只读指定 redb 快照中的玩家概览；不启动服务或重放 WAL。
    #[arg(long, conflicts_with_all = ["config", "listen", "seed_save", "package", "history_activity", "prepare_resources"])]
    pub(super) inspect_save_snapshot: Option<std::path::PathBuf>,
    /// 读取快照或导出录像的玩家 UID。
    #[arg(long, requires = "snapshot_source", default_value = "1")]
    pub(super) snapshot_uid: String,
    /// 从已提交的只读快照导出指定关卡的 Journal。
    #[arg(long, requires_all = ["replay_stage", "replay_out"], conflicts_with_all = ["save_display_catalog", "preview_maxed_save", "config", "listen", "seed_save", "package", "history_activity", "prepare_resources"])]
    pub(super) export_save_replay: Option<std::path::PathBuf>,
    /// 只从 stdin 接收原生录像 base64，并导出 Journal；不连接游戏服务。
    #[arg(long, requires = "replay_out", conflicts_with_all = ["inspect_save_snapshot", "save_display_catalog", "preview_maxed_save", "config", "listen", "seed_save", "package", "history_activity", "prepare_resources"])]
    pub(super) decode_save_replay: bool,
    #[arg(long, requires = "replay_source")]
    pub(super) replay_stage: Option<String>,
    /// 只导出本快照索引中选定的记录；省略时取当前代理槽。
    #[arg(long, requires = "export_save_replay")]
    pub(super) replay_record: Option<String>,
    /// 校验开战时资源发布及关卡；省略时仅提取 Journal。
    #[arg(long, requires = "export_save_replay")]
    pub(super) replay_resources: Option<std::path::PathBuf>,
    #[arg(long, requires = "replay_source")]
    pub(super) replay_out: Option<std::path::PathBuf>,
    /// 从指定内容包读取存档浏览所需的显示名称，不启动服务。
    #[arg(long, conflicts_with_all = ["inspect_save_snapshot", "config", "listen", "package", "history_activity", "prepare_resources"])]
    pub(super) save_display_catalog: Option<std::path::PathBuf>,
    /// 预览内容包的满配开局，不创建账号或启动服务。
    #[arg(long, conflicts_with_all = ["inspect_save_snapshot", "save_display_catalog", "config", "listen", "seed_save", "package", "history_activity", "prepare_resources", "resource_release"])]
    pub(super) preview_maxed_save: Option<std::path::PathBuf>,
    /// 配置文件路径（TOML）；缺省使用内置默认值
    #[arg(long, short = 'c')]
    pub(super) config: Option<String>,
    /// 离线校验主配置字段及静态约束，不启动、不访问数据文件或环境凭据。
    #[arg(long, requires = "config", conflicts_with_all = ["listen", "frozen_time", "seed_save", "package", "prepare_resources", "resource_release", "asset_profile", "check_asset_distribution"])]
    pub(super) check_config: bool,
    /// 离线读取唯一集成战略数据文件并校验，不启动服务或访问存档。
    #[arg(long)]
    pub(super) inspect_rlv2_data: bool,
    /// Provision an account offline from one JSON object on stdin; stop the service first.
    #[arg(long, requires = "config", conflicts_with_all = ["check_config", "listen", "launcher_stdin", "resource_release", "package", "history_activity", "prepare_resources"])]
    pub(super) provision_account: bool,
    /// 覆盖监听地址（如 127.0.0.1:8443）
    #[arg(long)]
    pub(super) listen: Option<String>,
    /// 冻结业务时钟（Unix 秒）：仅独立回环实例和空 log_dir，数据与管理令牌位于 .dtnext-clock-lab
    #[arg(long, conflicts_with = "history_activity")]
    pub(super) frozen_time: Option<i64>,
    /// 导入的旧存档 JSON（user 全量对象）作为每个玩家的初始状态模板
    #[arg(long)]
    pub(super) seed_save: Option<String>,
    /// 内容包目录（pkg/<content_hash>/），缺省读配置
    #[arg(long)]
    pub(super) package: Option<String>,
    /// 从所选本机发行生成寻访目录和完整原包抽取详情 JSON；裸内容包仅能关联表内轮播图。
    #[arg(long, requires = "package", conflicts_with_all = ["config", "listen", "seed_save",
        "launcher_stdin", "history_activity", "history_list", "check_custom_content", "prepare_resources",
        "resource_release", "check_asset_distribution", "inspect_stage_drops", "custom_content"])]
    pub(super) export_gacha_catalog: bool,
    /// 离线核对 data/drop.json 与指定已校验资源发行、关卡及业务时间。
    #[arg(long, requires_all = ["package", "drop_stage"], conflicts_with_all = [
        "config", "listen", "seed_save", "launcher_stdin", "history_activity", "history_list",
        "check_custom_content", "prepare_resources", "resource_release", "check_asset_distribution"
    ])]
    pub(super) inspect_stage_drops: bool,
    /// 要核对的关卡 ID，可用逗号分隔。
    #[arg(long, requires = "inspect_stage_drops", value_delimiter = ',')]
    pub(super) drop_stage: Vec<String>,
    /// 自定义内容 JSON，优先于主配置的 custom_content_path。
    #[arg(long, conflicts_with_all = ["history_list", "history_activity", "check_config", "prepare_resources", "check_asset_distribution"])]
    pub(super) custom_content: Option<std::path::PathBuf>,
    /// 用 --package 离线校验自定义内容并输出 JSON。
    #[arg(long, requires = "package", conflicts_with_all = [
        "history_list", "history_activity", "check_config", "prepare_resources", "resource_release",
        "check_asset_distribution", "asset_profile", "launcher_stdin", "listen", "seed_save", "frozen_time"
    ])]
    pub(super) check_custom_content: bool,
    /// 列出指定内容包或已验证的发行目录中的历史日程，不代表玩法可用。
    #[arg(long, requires = "package", conflicts_with_all = ["history_activity", "config", "listen", "seed_save", "frozen_time", "asset_profile", "check_asset_distribution"])]
    pub(super) history_list: bool,
    /// 将历史活动目录输出为 JSON，供本机启动器读取。
    #[arg(long, requires = "history_list")]
    pub(super) history_list_json: bool,
    /// 启动独立历史活动；--package 可明确指定不可变发行目录，仅使用其中的原包。
    #[arg(long, requires = "package", conflicts_with_all = ["config", "check_asset_distribution"])]
    pub(super) history_activity: Option<String>,
    /// 选定原期次的具体 Unix 秒。省略日期时继续同槽上次的时间。
    #[arg(long, requires = "history_activity", conflicts_with_all = ["history_day", "history_rewards"])]
    pub(super) history_at: Option<i64>,
    /// 从活动开始时刻起的第 N 个 24 小时区间，1 为首日。
    #[arg(
        long,
        requires = "history_activity",
        conflicts_with = "history_rewards"
    )]
    pub(super) history_day: Option<u32>,
    /// 进入作战关闭后、仍可以领奖的时段。
    #[arg(long, requires = "history_activity")]
    pub(super) history_rewards: bool,
    /// 命名漫游存档槽，用新槽可回到更早日期。
    #[arg(long, requires = "history_activity", default_value = "default")]
    pub(super) history_slot: String,
    /// 漫游存档根目录。
    #[arg(
        long,
        requires = "history_activity",
        default_value = "run/activity-history"
    )]
    pub(super) history_root: std::path::PathBuf,
    /// 自动匹配历史客户端资源并按需补齐缺档，平台可选 windows、android 或 ios。
    #[arg(long, requires = "history_activity", conflicts_with = "asset_profile", value_parser = history_platform)]
    pub(super) history_assets: Option<AssetPlatform>,
    /// 历史 CDN 归档目录（按平台组织，含 index.csv）。
    #[arg(
        long,
        requires = "history_assets",
        default_value = "data/resource-cache/resource-history"
    )]
    pub(super) history_asset_root: std::path::PathBuf,
    /// 在归档中指定确切的历史 CDN 版本，不允许晚于所选期次。
    #[arg(long, requires = "history_assets")]
    pub(super) history_resource_version: Option<String>,
    /// 启动时核对预检选定的内容包哈希。
    #[arg(long, requires = "history_activity")]
    pub(super) history_content_hash: Option<String>,
    /// 启动时核对预检选定的资源清单 SHA-256。
    #[arg(long, requires = "history_resource_version")]
    pub(super) history_manifest_sha256: Option<String>,
    /// 检查漫游期次、存档时钟和清单，不启动服务。
    #[arg(long, requires_all = ["history_activity", "history_assets"], conflicts_with_all = ["listen", "seed_save", "history_roster", "history_parent_stdin"])]
    pub(super) history_check: bool,
    /// 只检查本地已缓存的历史清单，不下载或写入。
    #[arg(long, requires = "history_check")]
    pub(super) history_cache_only: bool,
    /// 输出历史清单与同版本地对象可用性；无论缓存是否齐全都只读本地。
    #[arg(long, requires = "history_cache_only")]
    pub(super) history_local_availability: bool,
    /// 给新漫游槽提供只包含拥有干员 ID 的 JSON 数组。
    #[arg(long, requires = "history_activity", conflicts_with = "seed_save")]
    pub(super) history_roster: Option<std::path::PathBuf>,
    /// 启动器持有 stdin；关闭管道时正常停服。
    #[arg(long, requires = "history_activity")]
    pub(super) history_parent_stdin: bool,
    /// 普通服务由本机启动器托管；输入管道关闭后写快照并正常停服。
    #[arg(long, requires = "config", conflicts_with_all = ["check_config", "prepare_resources", "check_asset_distribution"])]
    pub(super) launcher_stdin: bool,
    /// 独立桌面托管：绑定当前档位和唯一运行目录；关闭 GUI 不停服。
    #[arg(long, requires_all = ["config", "resource_release"], conflicts_with_all = [
        "launcher_stdin", "history_activity", "history_parent_stdin", "history_list",
        "listen", "seed_save", "check_config", "prepare_resources", "check_asset_distribution",
        "frozen_time", "package",
    ])]
    pub(super) launcher_slot: Option<String>,
    /// Materialize the selected local template only if this numbered player has no saved data.
    #[arg(long, value_enum, requires = "launcher_slot")]
    pub(super) launcher_template: Option<LauncherTemplate>,
    /// A provisional desktop import host exits gracefully if its owning GUI pipe closes.
    #[arg(long, requires = "launcher_slot", conflicts_with = "launcher_template")]
    pub(super) launcher_import_parent: bool,
    /// Explicitly claim earned Record Restoration rewards on an existing local maxed slot.
    #[arg(long, requires = "launcher_template")]
    pub(super) claim_earned_record_restoration: bool,
    /// Prepare a matching resource release without running the server.
    #[arg(long, requires = "config", conflicts_with_all = ["resource_release", "history_list", "history_activity", "check_asset_distribution", "listen", "seed_save", "frozen_time"])]
    pub(super) prepare_resources: bool,
    /// 准备时锁定 resVersion，拒绝意外的上游换版。
    #[arg(long, requires = "prepare_resources")]
    pub(super) expect_res_version: Option<String>,
    /// 使用已安装 PC 客户端的资源目录，只读导入，不启动服务。
    #[arg(long, requires_all = ["prepare_resources", "installed_client_version"])]
    pub(super) resource_game_dir: Option<std::path::PathBuf>,
    #[arg(long, requires = "resource_game_dir")]
    pub(super) installed_client_version: Option<String>,
    /// 按不可变发布 ID 启动或检查，忽略 current.json，且不运行启动更新器。
    #[arg(long, requires = "config", conflicts_with_all = ["history_list", "history_activity"])]
    pub(super) resource_release: Option<String>,
    /// 校验已保存的资源分发配置并打印生效版本，不启动服务或更新内容包。
    #[arg(long)]
    pub(super) check_asset_distribution: bool,
    /// 检查资源配置时只输出 JSON 冲突报告，便于另存或脚本读取。
    #[arg(long, requires = "check_asset_distribution")]
    pub(super) asset_conflicts: bool,
    /// 读取并使用一个单独保存的资源分发 TOML，覆盖服务配置里的分发区段。
    #[arg(long)]
    pub(super) asset_profile: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub(super) enum LauncherTemplate {
    NewPlayer,
    Maxed,
}

impl From<LauncherTemplate> for dtnext_rules::SaveTemplate {
    fn from(value: LauncherTemplate) -> Self {
        match value {
            LauncherTemplate::NewPlayer => Self::NewPlayer,
            LauncherTemplate::Maxed => Self::Maxed,
        }
    }
}
