use anyhow::Context;
use clap::Parser;
use dtnext_config::{clock::Clock, AssetPlatform, Config};
use std::sync::Arc;
use tokio::net::TcpListener;

mod activity_history;
mod clock_sandbox;
mod listeners;
mod launcher_host;
mod desktop_recovery;
mod version_test_account;
mod management;
mod resources;
mod save_overview;

fn history_platform(name: &str) -> Result<AssetPlatform, &'static str> {
    match name {
        "windows" => Ok(AssetPlatform::Windows),
        "android" => Ok(AssetPlatform::Android),
        "ios" => Ok(AssetPlatform::Ios),
        _ => Err("漫游平台可选 windows、android 或 ios"),
    }
}

fn history_selection<'a>(
    args: &'a Args,
    history: &'a activity_history::History<'_>,
    time: i64,
    pin: Option<&'a activity_history::AssetPin>,
) -> anyhow::Result<Option<dtnext_net::assets::history::Selection<'a>>> {
    let Some(platform) = args.history_assets else { return Ok(None) };
    let (activity, start, through) = history.asset_window(time);
    let selected = args.history_resource_version.as_deref();
    if let Some(pin) = pin {
        anyhow::ensure!(selected.is_none_or(|version| version == pin.res_version),
            "显式选择的历史资源版本与所选发行不一致：{}", pin.res_version);
    }
    Ok(Some(dtnext_net::assets::history::Selection {
        root: &args.history_asset_root,
        platform, activity, start, through,
        exact: pin.map(|pin| pin.res_version.as_str()).or(selected),
    }))
}

async fn launcher_input_closed(enabled: bool) {
    if !enabled {
        return std::future::pending().await;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        let _ = tx.send(());
    });
    let _ = rx.await;
}

#[derive(Debug, Parser)]
#[command(name = "dtnext", version, about = "DoctorateNext game server (M1)")]
#[command(group(clap::ArgGroup::new("snapshot_source").args(["inspect_save_snapshot", "export_save_replay"])))]
#[command(group(clap::ArgGroup::new("replay_source").args(["export_save_replay", "decode_save_replay"])))]
struct Args {
    /// 桌面私有命令：只读已提交分区、创建备份或写入全新测试副本。不会覆盖任何已有档。
    #[arg(long, hide = true, exclusive = true)]
    desktop_snapshot: Option<String>,
    /// Read a fresh-slot import preview from stdin without opening any player store.
    #[arg(long, exclusive = true)]
    preview_player_import: Option<std::path::PathBuf>,
    /// 只读指定 redb 快照中的玩家概览；不启动服务或重放 WAL。
    #[arg(long, conflicts_with_all = ["config", "listen", "seed_save", "package", "history_activity", "prepare_resources"])]
    inspect_save_snapshot: Option<std::path::PathBuf>,
    /// 读取快照或导出录像的玩家 UID。
    #[arg(long, requires = "snapshot_source", default_value = "1")]
    snapshot_uid: String,
    /// 从已提交的只读快照导出指定关卡的 Journal。
    #[arg(long, requires_all = ["replay_stage", "replay_out"], conflicts_with_all = ["save_display_catalog", "preview_maxed_save", "config", "listen", "seed_save", "package", "history_activity", "prepare_resources"])]
    export_save_replay: Option<std::path::PathBuf>,
    /// 只从 stdin 接收原生录像 base64，并导出 Journal；不连接游戏服务。
    #[arg(long, requires = "replay_out", conflicts_with_all = ["inspect_save_snapshot", "save_display_catalog", "preview_maxed_save", "config", "listen", "seed_save", "package", "history_activity", "prepare_resources"])]
    decode_save_replay: bool,
    #[arg(long, requires = "replay_source")]
    replay_stage: Option<String>,
    /// 只导出本快照索引中选定的记录；省略时取当前代理槽。
    #[arg(long, requires = "export_save_replay")]
    replay_record: Option<String>,
    /// 校验开战时资源发布及关卡；省略时仅提取 Journal。
    #[arg(long, requires = "export_save_replay")]
    replay_resources: Option<std::path::PathBuf>,
    #[arg(long, requires = "replay_source")]
    replay_out: Option<std::path::PathBuf>,
    /// 从指定内容包读取存档浏览所需的显示名称，不启动服务。
    #[arg(long, conflicts_with_all = ["inspect_save_snapshot", "config", "listen", "package", "history_activity", "prepare_resources"])]
    save_display_catalog: Option<std::path::PathBuf>,
    /// 预览内容包的满配开局，不创建账号或启动服务。
    #[arg(long, conflicts_with_all = ["inspect_save_snapshot", "save_display_catalog", "config", "listen", "seed_save", "package", "history_activity", "prepare_resources", "resource_release"])]
    preview_maxed_save: Option<std::path::PathBuf>,
    /// 配置文件路径（TOML）；缺省使用内置默认值
    #[arg(long, short = 'c')]
    config: Option<String>,
    /// 离线校验主配置字段及静态约束，不启动、不访问数据文件或环境凭据。
    #[arg(long, requires = "config", conflicts_with_all = ["listen", "frozen_time", "seed_save", "package", "prepare_resources", "resource_release", "asset_profile", "check_asset_distribution"])]
    check_config: bool,
    /// 离线读取唯一集成战略数据文件并校验，不启动服务或访问存档。
    #[arg(long)]
    inspect_rlv2_data: bool,
    /// Provision an account offline from one JSON object on stdin; stop the service first.
    #[arg(long, requires = "config", conflicts_with_all = ["check_config", "listen", "launcher_stdin", "resource_release", "package", "history_activity", "prepare_resources"])]
    provision_account: bool,
    /// 覆盖监听地址（如 127.0.0.1:8443）
    #[arg(long)]
    listen: Option<String>,
    /// 冻结业务时钟（Unix 秒）：仅独立回环实例和空 log_dir，数据与管理令牌位于 .dtnext-clock-lab
    #[arg(long, conflicts_with = "history_activity")]
    frozen_time: Option<i64>,
    /// 导入的旧存档 JSON（user 全量对象）作为每个玩家的初始状态模板
    #[arg(long)]
    seed_save: Option<String>,
    /// 内容包目录（pkg/<content_hash>/），缺省读配置
    #[arg(long)]
    package: Option<String>,
    /// 从所选本机发行生成寻访目录和完整原包抽取详情 JSON；裸内容包仅能关联表内轮播图。
    #[arg(long, requires = "package", conflicts_with_all = ["config", "listen", "seed_save",
        "launcher_stdin", "history_activity", "history_list", "check_custom_content", "prepare_resources",
        "resource_release", "check_asset_distribution", "inspect_stage_drops", "custom_content"])]
    export_gacha_catalog: bool,
    /// 离线核对 data/drop.json 与指定已校验资源发行、关卡及业务时间。
    #[arg(long, requires_all = ["package", "drop_stage"], conflicts_with_all = [
        "config", "listen", "seed_save", "launcher_stdin", "history_activity", "history_list",
        "check_custom_content", "prepare_resources", "resource_release", "check_asset_distribution"
    ])]
    inspect_stage_drops: bool,
    /// 要核对的关卡 ID，可用逗号分隔。
    #[arg(long, requires = "inspect_stage_drops", value_delimiter = ',')]
    drop_stage: Vec<String>,
    /// 自定义内容 JSON，优先于主配置的 custom_content_path。
    #[arg(long, conflicts_with_all = ["history_list", "history_activity", "check_config", "prepare_resources", "check_asset_distribution"])]
    custom_content: Option<std::path::PathBuf>,
    /// 用 --package 离线校验自定义内容并输出 JSON。
    #[arg(long, requires = "package", conflicts_with_all = [
        "history_list", "history_activity", "check_config", "prepare_resources", "resource_release",
        "check_asset_distribution", "asset_profile", "launcher_stdin", "listen", "seed_save", "frozen_time"
    ])]
    check_custom_content: bool,
    /// 列出指定内容包或已验证的发行目录中的历史日程，不代表玩法可用。
    #[arg(long, requires = "package", conflicts_with_all = ["history_activity", "config", "listen", "seed_save", "frozen_time", "asset_profile", "check_asset_distribution"])]
    history_list: bool,
    /// 将历史活动目录输出为 JSON，供本机启动器读取。
    #[arg(long, requires = "history_list")]
    history_list_json: bool,
    /// 启动独立历史活动；--package 可明确指定不可变发行目录，仅使用其中的原包。
    #[arg(long, requires = "package", conflicts_with_all = ["config", "check_asset_distribution"])]
    history_activity: Option<String>,
    /// 选定原期次的具体 Unix 秒。省略日期时继续同槽上次的时间。
    #[arg(long, requires = "history_activity", conflicts_with_all = ["history_day", "history_rewards"])]
    history_at: Option<i64>,
    /// 从活动开始时刻起的第 N 个 24 小时区间，1 为首日。
    #[arg(long, requires = "history_activity", conflicts_with = "history_rewards")]
    history_day: Option<u32>,
    /// 进入作战关闭后、仍可以领奖的时段。
    #[arg(long, requires = "history_activity")]
    history_rewards: bool,
    /// 命名漫游存档槽，用新槽可回到更早日期。
    #[arg(long, requires = "history_activity", default_value = "default")]
    history_slot: String,
    /// 漫游存档根目录。
    #[arg(long, requires = "history_activity", default_value = "run/activity-history")]
    history_root: std::path::PathBuf,
    /// 自动匹配历史客户端资源并按需补齐缺档，平台可选 windows、android 或 ios。
    #[arg(long, requires = "history_activity", conflicts_with = "asset_profile", value_parser = history_platform)]
    history_assets: Option<AssetPlatform>,
    /// 历史 CDN 归档目录（按平台组织，含 index.csv）。
    #[arg(long, requires = "history_assets", default_value = "data/resource-cache/resource-history")]
    history_asset_root: std::path::PathBuf,
    /// 在归档中指定确切的历史 CDN 版本，不允许晚于所选期次。
    #[arg(long, requires = "history_assets")]
    history_resource_version: Option<String>,
    /// 启动时核对预检选定的内容包哈希。
    #[arg(long, requires = "history_activity")]
    history_content_hash: Option<String>,
    /// 启动时核对预检选定的资源清单 SHA-256。
    #[arg(long, requires = "history_resource_version")]
    history_manifest_sha256: Option<String>,
    /// 检查漫游期次、存档时钟和清单，不启动服务。
    #[arg(long, requires_all = ["history_activity", "history_assets"], conflicts_with_all = ["listen", "seed_save", "history_roster", "history_parent_stdin"])]
    history_check: bool,
    /// 只检查本地已缓存的历史清单，不下载或写入。
    #[arg(long, requires = "history_check")]
    history_cache_only: bool,
    /// 输出历史清单与同版本地对象可用性；无论缓存是否齐全都只读本地。
    #[arg(long, requires = "history_cache_only")]
    history_local_availability: bool,
    /// 给新漫游槽提供只包含拥有干员 ID 的 JSON 数组。
    #[arg(long, requires = "history_activity", conflicts_with = "seed_save")]
    history_roster: Option<std::path::PathBuf>,
    /// 启动器持有 stdin；关闭管道时正常停服。
    #[arg(long, requires = "history_activity")]
    history_parent_stdin: bool,
    /// 普通服务由本机启动器托管；输入管道关闭后写快照并正常停服。
    #[arg(long, requires = "config", conflicts_with_all = ["check_config", "prepare_resources", "check_asset_distribution"])]
    launcher_stdin: bool,
    /// 独立桌面托管：绑定当前档位和唯一运行目录；关闭 GUI 不停服。
    #[arg(long, requires_all = ["config", "resource_release"], conflicts_with_all = [
        "launcher_stdin", "history_activity", "history_parent_stdin", "history_list",
        "listen", "seed_save", "check_config", "prepare_resources", "check_asset_distribution",
        "frozen_time", "package",
    ])]
    launcher_slot: Option<String>,
    /// Materialize the selected local template only if this numbered player has no saved data.
    #[arg(long, value_enum, requires = "launcher_slot")]
    launcher_template: Option<LauncherTemplate>,
    /// A provisional desktop import host exits gracefully if its owning GUI pipe closes.
    #[arg(long, requires = "launcher_slot", conflicts_with = "launcher_template")]
    launcher_import_parent: bool,
    /// Explicitly claim earned Record Restoration rewards on an existing local maxed slot.
    #[arg(long, requires = "launcher_template")]
    claim_earned_record_restoration: bool,
    /// Prepare a matching resource release without running the server.
    #[arg(long, requires = "config", conflicts_with_all = ["resource_release", "history_list", "history_activity", "check_asset_distribution", "listen", "seed_save", "frozen_time"])]
    prepare_resources: bool,
    /// 准备时锁定 resVersion，拒绝意外的上游换版。
    #[arg(long, requires = "prepare_resources")]
    expect_res_version: Option<String>,
    /// 使用已安装 PC 客户端的资源目录，只读导入，不启动服务。
    #[arg(long, requires_all = ["prepare_resources", "installed_client_version"])]
    resource_game_dir: Option<std::path::PathBuf>,
    #[arg(long, requires = "resource_game_dir")]
    installed_client_version: Option<String>,
    /// 按不可变发布 ID 启动或检查，忽略 current.json，且不运行启动更新器。
    #[arg(long, requires = "config", conflicts_with_all = ["history_list", "history_activity"])]
    resource_release: Option<String>,
    /// 校验已保存的资源分发配置并打印生效版本，不启动服务或更新内容包。
    #[arg(long)]
    check_asset_distribution: bool,
    /// 检查资源配置时只输出 JSON 冲突报告，便于另存或脚本读取。
    #[arg(long, requires = "check_asset_distribution")]
    asset_conflicts: bool,
    /// 读取并使用一个单独保存的资源分发 TOML，覆盖服务配置里的分发区段。
    #[arg(long)]
    asset_profile: Option<std::path::PathBuf>,
}

fn validate_auth(cfg: &Config) -> anyhow::Result<dtnext_net::AuthMode> {
    let mode = dtnext_net::AuthMode::parse(&cfg.auth_mode)
        .context("auth_mode 必须为 single、dev 或 managed")?;
    if mode == dtnext_net::AuthMode::Managed {
        anyhow::ensure!(cfg.user_accounts.is_some(), "managed 模式需要 [user_accounts]");
        anyhow::ensure!(cfg.log_dir.is_some(), "managed 模式需要 log_dir");
    }
    Ok(mode)
}

fn server_clock(frozen: Option<i64>, store: &dtnext_store::ConfigStore) -> anyhow::Result<Clock> {
    let Some(business) = frozen else { return Ok(Clock::new(None)) };
    const KEY: &str = "clock/realtime_phases";
    let wall = Clock::new(None).server_time_seconds();
    // 配置库与漫游槽一起保存。服务运行中只依赖单调时钟，停机时长在启动时补入。
    if let Some(bytes) = store.config_get(KEY)? {
        let (base, saved_wall): (i64, i64) = dtnext_json::from_slice(&bytes)
            .context("读取阶段时钟起点")?;
        let phase = base.saturating_add(wall.saturating_sub(saved_wall).max(0));
        if (base..=phase).contains(&business) {
            return Ok(Clock::resume_frozen(business, phase));
        }
    }
    let anchor = serde_json::to_vec(&(business, wall))?;
    store.apply([(KEY, dtnext_store::ConfigWrite::Replace(anchor))])?;
    Ok(Clock::new(frozen))
}

fn main() -> std::process::ExitCode {
    match run_server() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) if error.is::<LoggedFailure>() => std::process::ExitCode::FAILURE,
        Err(error) => {
            dtnext_log::report_error("server", &format!("{error:#}"));
            std::process::ExitCode::FAILURE
        }
    }
}

#[derive(Debug)]
struct LoggedFailure;

impl std::fmt::Display for LoggedFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("server runtime failed (recorded in diagnostic log)")
    }
}
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum LauncherTemplate { NewPlayer, Maxed }

impl From<LauncherTemplate> for dtnext_rules::SaveTemplate {
    fn from(value: LauncherTemplate) -> Self {
        match value {
            LauncherTemplate::NewPlayer => Self::NewPlayer,
            LauncherTemplate::Maxed => Self::Maxed,
        }
    }
}

fn preview_player_import(path: &std::path::Path) -> anyhow::Result<()> {
    use dtnext_shard::SaveImportError;
    use std::io::Read as _;
    let path = path.canonicalize()?;
    let id = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("无效的本地资源发行")?
        .to_owned();
    let opened = dtnext_data::resources::OpenedRelease::verify_dir(path, &id)?;
    let package = opened.package.as_ref().context("本地发行缺少内容包")?;
    let mut bytes = Vec::new();
    const LIMIT: u64 = 8 * 1024 * 1024;
    std::io::stdin()
        .lock()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= LIMIT, "存档超过 8 MiB");
    let result =
        dtnext_shard::preview_new_import(package, &bytes).map_err(|error| match error {
            SaveImportError::Invalid(message) | SaveImportError::Conflict(message) => {
                anyhow::anyhow!(message)
            }
            _ => anyhow::anyhow!("无法验证导入存档"),
        })?;
    let mut result = serde_json::to_value(result)?;
    result["uid"] = serde_json::json!("1");
    result["applied"] = serde_json::json!(false);
    println!("{}", result);
    Ok(())
}

#[tokio::main]
async fn run_server() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.inspect_rlv2_data {
        println!("{}", dtnext_shard::RuleCatalogs::load_rlv2()?.inspect());
        return Ok(());
    }
    if let Some(request) = args.desktop_snapshot.as_deref() { return desktop_recovery::run(request); }
    if let Some(path) = args.preview_player_import.as_deref() {
        return preview_player_import(path);
    }
    let desktop_host = args.launcher_slot.as_deref().map(|slot| -> anyhow::Result<_> {
        launcher_host::Host::start(slot,
            args.config.as_deref().context("missing desktop config")?.as_ref(),
            args.resource_release.as_deref().context("missing desktop release")?)
    }).transpose()?;
    if let Some(path) = &args.export_save_replay {
        return save_overview::export_replay(
            path, &args.snapshot_uid,
            args.replay_stage.as_deref().context("未指定录像关卡")?,
            args.replay_record.as_deref(), args.replay_resources.as_deref(),
            args.replay_out.as_deref().context("未指定录像输出路径")?,
        );
    }
    if args.decode_save_replay {
        return save_overview::decode_replay_stdin(
            args.replay_out.as_deref().context("未指定录像输出路径")?,
            args.replay_stage.as_deref(),
        );
    }
    if let Some(path) = &args.save_display_catalog {
        return save_overview::print_display_catalog(path);
    }
    if let Some(path) = &args.preview_maxed_save {
        return save_overview::print_maxed_template(path);
    }
    if let Some(path) = &args.inspect_save_snapshot {
        return save_overview::print_snapshot(path, &args.snapshot_uid);
    }
    let mut cfg = match &args.config {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("read config file: {path}"))?;
            Config::from_toml(&text)?
        }
        None => Config::default(),
    };
    if args.provision_account {
        anyhow::ensure!(args.frozen_time.is_none() && cfg.frozen_time.is_none(),
            "测试时钟不能创建或更改正式账号");
        anyhow::ensure!(validate_auth(&cfg)? == dtnext_net::AuthMode::Managed, "provisioning requires managed auth");
        let accounts = cfg.user_accounts.as_ref().context("missing account config")?;
        let uid = dtnext_net::provision_user_from_reader(accounts, std::io::stdin().lock())?;
        println!("{uid}");
        return Ok(());
    }
    if args.check_config {
        validate_auth(&cfg)?;
        dtnext_log::validate_config(cfg.log.clone())?;
        println!("配置校验通过（未加载运行数据或启动服务）");
        return Ok(());
    }
    let custom_content_path = args.custom_content.as_ref().or(cfg.custom_content_path.as_ref()).cloned();
    if args.export_gacha_catalog {
        let dir = args.package.as_deref().context("未指定内容包或发行目录")?;
        let (package, release) = resources::open_history_source(dir)?;
        return management::catalog::export_pools(&package, release.as_ref());
    }
    if args.inspect_stage_drops {
        let dir = args.package.as_deref().context("未指定内容包或资源发行")?;
        let package = resources::with_custom_content(resources::open_history_source(dir)?.0, custom_content_path.as_deref())?;
        let patterns = dtnext_shard::RuleCatalogs::load_drops()?;
        package.bind_rule_inputs(vec![patterns.clone()])?;
        let now = Clock::new(args.frozen_time).server_time_seconds();
        let stages: Vec<_> = args.drop_stage.iter().map(|id| if id == "*" {
            dtnext_rules::battle::drop_patterns::audit(&patterns,&package,now)
        } else { dtnext_rules::battle::drop_patterns::explain(&patterns, &package, id.trim(), now) }).collect();
        println!("{}", serde_json::json!({
            "clientVersion": package.release.as_ref().and_then(|r| r.client_version.as_deref()),
            "businessTime": now, "stages": stages
        }));
        return Ok(());
    }
    if args.check_custom_content {
        let dir = args.package.as_deref().context("--check-custom-content 需要 --package")?;
        let path = custom_content_path.as_deref()
            .context("--check-custom-content 需要 --custom-content 或 custom_content_path")?;
        let package = resources::with_custom_content(resources::open_package(dir)?, Some(path))?;
        let (hash, rows) = package.custom_content_summary().context("自定义内容未加载")?;
        println!("{}", serde_json::json!({
            "contentHash": package.content_hash,
            "customContentHash": hash,
            "rows": rows,
        }));
        return Ok(());
    }
    let (history_package, history_release) = if args.history_list || args.history_activity.is_some() {
        let dir = args.package.as_deref().context("历史活动需要 --package")?;
        let (package, release) = resources::open_history_source(dir)?;
        if let Some(expected) = &args.history_content_hash {
            anyhow::ensure!(
                package.content_hash.eq_ignore_ascii_case(expected),
                "漫游内容包已变化，请重新检查"
            );
        }
        (Some(Arc::new(package)), release)
    } else {
        (None, None)
    };
    let history_pin = history_release.as_ref().map(activity_history::AssetPin::from_release).transpose()?;
    let today = Clock::new(None).server_time_seconds();
    if args.history_list {
        return activity_history::list(history_package.as_deref().expect("history package"), today, args.history_list_json);
    }
    let history = args.history_activity.as_ref().zip(history_package.as_deref())
        .map(|(activity, package)| activity_history::History::open(
            package, activity, today, args.history_at, args.history_day, args.history_rewards,
            args.history_assets,
        )).transpose()?;
    let history_root = args.history_root.as_path();
    let history_slot = args.history_slot.as_str();
    if args.history_check {
        let history = history.as_ref().context("history activity required")?;
        let package = history_package.as_deref().context("history package required")?;
        let (time, saved) = history.inspect(package, history_root, history_slot)?;
        let selection = history_selection(&args, history, time, history_pin.as_ref())?
            .context("history asset platform required")?;
        let assets = if args.history_local_availability {
            dtnext_net::assets::history::cached_report(selection).await?
        } else {
            dtnext_net::assets::history::check(selection, args.history_cache_only).await?
        };
        if !args.history_local_availability || assets["availability"]["manifestVerified"] == true {
            if let Some(pin) = &history_pin {
                pin.verify(&assets)?;
            }
        }
        println!("{}", serde_json::json!({
            "activity": args.history_activity, "slot": history_slot, "time": time,
            "savedTime": saved, "contentHash": package.content_hash,
            "release": package.release, "assets": assets,
        }));
        return Ok(());
    }
    let history_dir = if let (Some(history), Some(package)) = (&history, &history_package) {
        let address: std::net::SocketAddr = args.listen.as_deref()
            .unwrap_or(activity_history::DEFAULT_LISTEN)
            .parse().context("漫游需要数字回环监听地址")?;
        anyhow::ensure!(address.ip().is_loopback(), "历史活动漫游只允许监听本机回环");
        Some(history.configure(
            &mut cfg,
            package,
            history_root,
            history_slot,
            address,
        )?)
    } else {
        None
    };
    if let Some(path) = &args.asset_profile {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read asset profile: {}", path.display()))?;
        cfg.asset_distribution = Some(toml::from_str(&text)
            .with_context(|| format!("parse asset profile: {}", path.display()))?);
    }
    let listen = args.listen.clone().unwrap_or_else(|| cfg.listen.clone());
    let mut frozen = args.frozen_time.or(cfg.frozen_time);
    let auth_mode = validate_auth(&cfg)?;
    let test_root = cfg.version_test_account_dir.clone();
    if args.claim_earned_record_restoration {
        anyhow::ensure!(matches!(args.launcher_template, Some(LauncherTemplate::Maxed)),
            "Record Restoration catch-up requires an existing local maxed slot");
    }
    if args.launcher_template.is_some() || args.launcher_import_parent {
        let slot = args.launcher_slot.as_deref().context("Missing desktop slot")?;
        let work = std::env::current_dir()?.canonicalize()?;
        let listen: std::net::SocketAddr = listen.parse().context("Invalid local template listener")?;
        anyhow::ensure!(slot.starts_with("slot-") && test_root.is_none()
            && listen.ip().is_loopback() && auth_mode == dtnext_net::AuthMode::Single
            && cfg.server_uid == "1" && cfg.external_pay.is_none() && !cfg.shop_free_cash_purchase
            && cfg.seed_save.is_none() && cfg.package.is_none() && custom_content_path.is_none()
            && cfg.log_dir.as_deref() == Some("state/logs"),
            "Desktop templates require the normal isolated numbered local player store");
        // The normal relative paths must not be redirected before first materialization.
        for rel in ["state", "state/logs"] {
            let expected = work.join(rel);
            anyhow::ensure!(!expected.try_exists()? || expected.canonicalize()? == expected,
                "Local player state directory is redirected");
        }
    }
    if let Some(root) = &test_root {
        let addr: std::net::SocketAddr = listen.parse().context("版本测试服需要数字回环监听地址")?;
        anyhow::ensure!(addr.ip().is_loopback() && auth_mode == dtnext_net::AuthMode::Single,
            "版本测试账号只允许在 single 回环服务启用");
        anyhow::ensure!(root.is_absolute() && history.is_none(), "版本测试账号需要独立绝对路径，不能与历史活动漫游合用");
        anyhow::ensure!(args.package.is_none() && cfg.package.is_none()
            && args.seed_save.is_none() && cfg.seed_save.is_none(),
            "版本测试账号使用已验证的完整发布，不能指定独立 package 或 seed_save");
        anyhow::ensure!(custom_content_path.is_none(), "版本测试账号不能加载自定义内容");
    }

    if args.prepare_resources {
        let resource_config = cfg.resource_update.as_ref().context("no resource_update configured")?;
        return resources::prepare_candidate(
            resource_config,
            args.expect_res_version.as_deref(),
            args.resource_game_dir.as_deref().zip(args.installed_client_version.as_deref()),
            args.package.as_deref(),
            cfg.package.as_deref(),
            cfg.asset_distribution.as_ref(),
        ).await;
    }
    // Historical slots have their own package/time validation and their own storage tree.
    let _clock_lease = if history_dir.is_none() && !args.check_asset_distribution
        && !args.asset_conflicts && test_root.is_none() {
        clock_sandbox::prepare(&mut cfg, frozen, &listen, args.launcher_slot.is_some())?
    } else {
        anyhow::ensure!(test_root.is_none() || frozen.is_none(),
            "不能把测试时钟用于版本测试账号；请使用独立的空 log_dir");
        None
    };
    // Refuse an incompatible instance before opening mutable config/account stores.
    // Asset-only checks and release preparation do not open the player store.
    if !args.check_asset_distribution && test_root.is_none() {
        if let Some(root) = cfg.log_dir.as_deref() {
            dtnext_store::validate_player_store_root(std::path::Path::new(root))
                .context("玩家存档目录格式不兼容，请配置一个全新的 log_dir；旧数据未改动")?;
        }
    }
    let _logging = if args.asset_conflicts {
        None
    } else {
        Some(dtnext_log::init(cfg.log.clone(), "server")?)
    };
    let runtime_result = async {
    let release_config = cfg.resource_update.as_ref().cloned().map(|mut config| {
        if args.check_asset_distribution {
            config.on_start = false;
        }
        config
    });
    let mut opened_release =
        resources::prepare(release_config.as_ref(), args.resource_release.as_deref()).await?;
    let mut assets = cfg.asset_distribution.as_ref().map(|asset_config| {
        resources::distribution(asset_config, opened_release.as_ref().map(|value| &value.release))
            .map(Arc::new)
    }).transpose()?;
    if let Some(distribution) = &assets {
        tracing::info!(version = %distribution.active, patched = distribution.patched, decisions = distribution.conflict_count(), "asset distribution ready");
    }
    if args.check_asset_distribution {
        let result = assets.as_ref().context("no asset_distribution configured")?;
        if args.asset_conflicts {
            println!("{}", result.conflict_report()?);
        } else {
            println!("resVersion={} patched={}", result.active, result.patched);
        }
        return Ok(());
    }
    let rule_catalogs = dtnext_shard::RuleCatalogs::load()?;
    let package = match &history_package {
        Some(package) => Some(Arc::clone(package)),
        None => resources::load_runtime_package(
            args.package.as_deref(),
            cfg.package.as_deref(),
            &mut opened_release,
            custom_content_path.as_deref(),
            cfg.custom_gameplay_inputs && rule_catalogs.rlv2.custom_enabled,
        )?,
    };
    if let Some(package) = package.as_deref() { rule_catalogs.bind(package)?; }
    let resource_release = history_release.or_else(|| opened_release.map(|value| value.release));
    if args.launcher_template.is_some() || args.launcher_import_parent {
        let release = resource_release.as_ref().context("Missing verified resource release for local template/import")?;
        let resource = release.manifest.res_version.as_deref().filter(|v| !v.is_empty())
            .context("Local template release missing res_version")?;
        anyhow::ensure!(release.manifest.package.is_some()
            && assets.as_ref().is_some_and(|dist| dist.active == resource && dist.patched == 0),
            "Local templates require the matching installed resource distribution and package");
    }
    if let Some(root) = &test_root {
        let release = resource_release.as_ref().context("版本测试账号需要已验证的完整资源发布")?;
        let res_version = release.manifest.res_version.as_deref().filter(|v| !v.is_empty())
            .context("版本测试账号需要发布记录中的 res_version")?;
        anyhow::ensure!(release.manifest.package.is_some(), "版本测试账号需要发布自带的内容包");
        if let Some(distribution) = &assets {
            anyhow::ensure!(distribution.active == res_version && distribution.patched == 0,
                "当前资源分发与测试账号内容包不一致；请选择同版本未叠加的资源");
        }
        version_test_account::configure(&mut cfg, root, release)?;
        if let Some(root) = cfg.log_dir.as_deref() {
            dtnext_store::validate_player_store_root(std::path::Path::new(root))
                .context("版本测试存档目录格式不兼容，请更换独立测试目录；旧数据未改动")?;
        }
    }
    // Historical release auxiliary files have an integrity hash, not evidence that the
    // game supplied their contents for this edition. Custom gameplay has its own input paths.
    let content_configs = if cfg.custom_gameplay_inputs {
        dtnext_shard::load_standalone_content_configs(&cfg)?
    } else {
        Default::default()
    };
    tracing::info!(release = resource_release.as_ref().map(|r| r.id.as_str()),
        custom = cfg.custom_gameplay_inputs, keys = content_configs.len(), "gameplay inputs ready");
    let plugin_delivery = cfg.plugin_delivery.as_ref()
        .map(dtnext_net::plugin_delivery::PluginDelivery::load)
        .transpose()?.map(Arc::new);
    tracing::info!(
        listen = %listen,
        shards = cfg.shards,
        auth_mode = %cfg.auth_mode,
        max_players_per_shard = cfg.max_players_per_shard,
        max_hot_players_per_shard = cfg.max_hot_players_per_shard,
        snapshot_interval_ms = cfg.snapshot_interval_ms,
        frozen_time = ?frozen,
        "dtnext starting"
    );

    let listener = TcpListener::bind(&listen)
        .await
        .with_context(|| format!("bind {listen}"))?;
    let game_address = listener.local_addr()?;
    if auth_mode == dtnext_net::AuthMode::Managed {
        anyhow::ensure!(game_address.ip().is_loopback(), "managed accounts require a loopback HTTP listener behind a TLS reverse proxy");
    }
    let seed_save = args.seed_save.clone().or_else(|| cfg.seed_save.clone());
    let mut seed = match &seed_save {
        Some(path) => {
            let bytes = std::fs::read(path).with_context(|| format!("read seed save: {path}"))?;
            let seed = dtnext_shard::PlayerSeed::from_save_json(&bytes)
                .with_context(|| format!("import seed save: {path}"))?;
            tracing::info!(path = %path, bytes = bytes.len(), "player seed loaded");
            seed
        }
        None => {
            tracing::info!("no seed_save configured; using minimal player state");
            dtnext_shard::PlayerSeed::starter()?
        }
    };
    let log_dir = cfg.log_dir.clone().map(std::path::PathBuf::from);
    let shards = dtnext_shard::ShardRouter::resolve_shards(log_dir.as_deref(), cfg.shards)?;
    let config_path = cfg
        .config_path
        .clone()
        .unwrap_or_else(|| "data/config.redb".to_string());
    let config_store = Arc::new(
        dtnext_store::ConfigStore::open(
            std::path::Path::new(&config_path),
            cfg.storage.config_cache_mib * 1024 * 1024,
        )
            .with_context(|| format!("open config store: {config_path}"))?,
    );
    let history_start = if let Some(history) = &history {
        let package = history_package.as_deref().context("history package required")?;
        let slot = history.prepare_slot(&config_store, args.history_roster.as_deref(), package)?;
        let time = slot.time;
        if seed_save.is_some() {
            let mut player = seed.instantiate();
            let future = player.get_i64(&["status", "lastRefreshTs"]).is_some_and(|ts| ts > time);
            anyhow::ensure!(!future, "种子存档晚于所选历史时间；请用当期存档或省略 --seed-save");
        }
        if let Some(selection) = history_selection(&args, history, time, history_pin.as_ref())? {
            let activity = selection.activity;
            let distribution = dtnext_net::assets::history::load(selection).await?;
            if history_pin.is_some() || args.history_manifest_sha256.is_some() {
                let report = distribution.preparation_report()?;
                if let Some(pin) = &history_pin {
                    pin.verify(&report)?;
                }
                if let Some(expected) = &args.history_manifest_sha256 {
                    anyhow::ensure!(
                        report["manifestSha256"].as_str().is_some_and(|hash| hash.eq_ignore_ascii_case(expected)),
                        "历史资源清单已变化，请重新检查"
                    );
                }
            }
            tracing::info!(%activity, version = %distribution.active, "historical assets ready");
            assets = Some(Arc::new(distribution));
        }
        if let Some(roster_seed) = slot.player_seed()? {
            seed = roster_seed;
        }
        frozen = Some(time);
        Some(slot)
    } else {
        None
    };
    let imported = dtnext_shard::import_startup_configs(&config_store, &cfg)?;
    tracing::info!(
        path = %config_path,
        imported,
        keys = config_store.config_keys("")?.len(),
        "config store ready"
    );
    let crisis_v1_season = cfg
        .crisis_v1_season
        .clone()
        .unwrap_or_else(|| "cc1".to_string());
    let crisis_v2_season = cfg
        .crisis_v2_season
        .clone()
        .unwrap_or_else(|| "cc1".to_string());
    let shop_free_cash = cfg.shop_free_cash_purchase;
    let desktop_stamp = desktop_host.as_ref().and_then(|_| package.as_ref())
        .map(|pack| (test_root.is_some(), pack.content_hash.clone()));
    let manage_package = package.clone();
    let options = dtnext_shard::ShardOptions {
        log_dir,
        autochess_hidden_boss: cfg.autochess_hidden_boss.clone(),
        autochess_season_path: cfg.autochess_season_path.as_ref().map(std::path::PathBuf::from),
        autochess_regulation_path: cfg.autochess_regulation_path.as_ref().map(std::path::PathBuf::from),
        package,
        rule_catalogs: Some(rule_catalogs),
        config: Some(config_store.clone()),
        content_configs,
        custom_gameplay_inputs: cfg.custom_gameplay_inputs,
        custom_rune_catalog_path: cfg.custom_rune_catalog_path.clone(),
        max_players_per_shard: cfg.max_players_per_shard.max(1),
        max_hot_players_per_shard: cfg.max_hot_players_per_shard,
        snapshot_interval_ms: cfg.snapshot_interval_ms,
        cache_mib: cfg.storage.shard_cache_mib,
        shard_database: cfg.storage.shard_database,
        require_storage_on_start: cfg.storage.require_shard_storage_on_start,
        specialization_time_zero: cfg.specialization_time_zero,
        shop_free_cash,
        purchase_restrictions: std::sync::Arc::new(cfg.purchase_restrictions.clone()),
        crisis_v1_season,
        crisis_v2_season,
        crisis_v2_start_ts: cfg.crisis_v2_start_ts,
        rune_archive_day: cfg.rune_archive_day,
    };
    let router = Arc::new(
        dtnext_shard::ShardRouter::spawn(shards, seed, options).context("spawn shard runtime")?,
    );
    let template = args.launcher_template.map(dtnext_rules::SaveTemplate::from)
        // Compatibility for explicitly configured dedicated roots. Existing data is immutable
        // during template initialization.
        .or_else(|| test_root.as_ref().map(|_| dtnext_rules::SaveTemplate::Maxed));
    if args.claim_earned_record_restoration {
        let claimed = version_test_account::claim_earned_record_restoration(
            &router, &cfg.server_uid, Clock::new(frozen).server_time_seconds(),
        ).await.context("Claim earned Record Restoration")?;
        tracing::info!(claimed, "Existing local Record Restoration catch-up");
    } else if let Some(template) = template {
        let created = version_test_account::prepare(&router, &cfg.server_uid, template,
            Clock::new(frozen).server_time_seconds()).await.context("Initialize local player template")?;
        tracing::info!(created, "Local template initialization checked");
    }
    tracing::info!(
        shards,
        max_players_per_shard = cfg.max_players_per_shard,
        auth_mode = ?auth_mode,
        "shard runtime ready"
    );
    let social_path = cfg
        .social_path
        .clone()
        .unwrap_or_else(|| "data/social.redb".to_string());
    let friend_rules = dtnext_rules::social::friend_rules(manage_package.as_deref());
    let social = dtnext_social::SocialStore::open(&social_path, router.clone(), friend_rules)
        .with_context(|| format!("open social state: {social_path}"))?;
    tracing::info!(path = %social_path, "social state ready");
    let capture = dtnext_net::capture::Capture::new(
        cfg.capture.capacity,
        cfg.capture.max_body_bytes,
    );
    let local_desktop = desktop_host.is_some() && game_address.ip().is_loopback();
    let earned_progress_enabled = local_desktop
        && auth_mode == dtnext_net::AuthMode::Single && cfg.server_uid == "1";
    let backend = management::backend::RouterBackend::new(
        &router, capture.clone(), social.clone(), local_desktop, earned_progress_enabled,
    );
    let listeners = listeners::GameListeners::bind(game_address.ip(), &cfg).await?;
    let state = dtnext_net::ServerState::new(
        cfg.server_uid.clone(),
        cfg.dev_secret.clone(),
        cfg.major_version.clone(),
        auth_mode,
        router,
        social,
        capture,
    ).with_user_accounts(cfg.user_accounts.as_ref())?;
    let state = if game_address.ip().is_loopback() && auth_mode == dtnext_net::AuthMode::Single && history.is_none() {
        state.with_local_quest_assists(dtnext_rules::social::local_quest_assist_catalog(manage_package.as_deref()))
    } else {
        state
    };
    let constants = manage_package.as_deref()
        .and_then(|p| p.root_record("gamedata_const", "clz_Torappu_GameDataConsts"));
    let channel_supported = constants.as_ref().and_then(|r| r.str("CommunicationChannelBusType")) == Some("communication_channel");
    let gacha_supported = constants.as_ref().and_then(|r| r.str("GachaLogBusType")) == Some("ak_gacha_log");
    let bulletins = manage_package.as_deref().and_then(dtnext_rules::web_portal::bulletins);
    let state = if game_address.ip().is_loopback() {
        state.with_web_portal(cfg.communication_channel_dir.as_deref(), channel_supported, gacha_supported, bulletins)
    } else { state };
    let state = Arc::new(listeners.advertise(state, &cfg)
        .with_arkhub_pixel_review(cfg.arkhub_pixel_review_token_env.as_deref(), cfg.arkhub_pixel_public_origin.as_deref())?
        .with_multiplay_policy(cfg.multiplay_policy)
        .context("open configured multiplayer diagnostic directory")?
        .with_multiplay_outbox(cfg.log_dir.as_deref().map(|root| {
            std::path::Path::new(root).join("multiplay-outbox.redb")
        }).as_deref()).context("open multiplayer result outbox")?
        .with_survey_urls(&cfg.survey_urls)?
        .with_building_emoji_catalog(&cfg.building_emoji_catalog)?
        .with_external_pay(cfg.external_pay.as_ref(), cfg.log_dir.is_some(), cfg.shop_free_cash_purchase)?);
    if let Some((dir, slot)) = history_dir.zip(history_start) {
        slot.commit(&config_store)?;
        tracing::info!(activity = ?args.history_activity, frozen_time = slot.time, work_dir = %dir.display(),
            address = %game_address, "history roam ready");
    }
    let clock = if cfg.log_dir.is_some() {
        server_clock(frozen, &config_store)?
    } else {
        Clock::new(frozen)
    };
    let mut listener_tasks = listeners.start(clock, &state);
    let friends = state.social.clone();
    listener_tasks.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            friends.retry_pending(clock.server_time_seconds()).await;
        }
    });
    let mut manage_shutdown = None;
    let mut manage_thread = None;
    if let Some(addr) = cfg.manage.listen.clone() {
        let token_path = cfg
            .manage
            .token_file
            .clone()
            .unwrap_or_else(|| "run/admin-token".to_string());
        match dtnext_manage::TokenFile::load_or_create(&token_path) {
            Ok(token) => {
                tracing::info!(
                    token_fingerprint = %token.fingerprint(),
                    path = %token.path().display(),
                    "admin token ready"
                );
                let mut ctx = dtnext_manage::ManageContext::new(
                    cfg.manage.clone(),
                    backend,
                    token,
                    env!("CARGO_PKG_VERSION").to_string(),
                );
                ctx.clock = clock;
                if cfg.client_lua_console && cfg.manage.lua_console_write
                    && game_address.ip() == std::net::Ipv4Addr::LOCALHOST
                {
                    ctx.lua_console_game_port = Some(game_address.port());
                }
                ctx.runtime_ap_regeneration = dtnext_rules::ap_regeneration_summary(manage_package.as_deref());
                if let Some(package) = manage_package.as_deref() {
                    ctx.catalog = management::catalog::from_package(package, resource_release.as_ref())?;
                    ctx.runtime_resources = Some(management::catalog::runtime_resources(package, cfg.custom_gameplay_inputs));
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                let spawn = std::thread::Builder::new()
                    .name("manage".to_string())
                    .spawn(move || {
                        let rt = match tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                        {
                            Ok(rt) => rt,
                            Err(err) => {
                                tracing::error!(error = %err, "admin runtime build failed");
                                return;
                            }
                        };
                        if let Err(err) = rt.block_on(dtnext_manage::serve(addr, ctx, rx)) {
                            tracing::error!(error = %err, "admin plane stopped");
                        }
                    });
                match spawn {
                    Ok(join) => {
                        manage_shutdown = Some(tx);
                        manage_thread = Some(join);
                    }
                    Err(err) => tracing::warn!(error = %err, "admin thread spawn failed"),
                }
            }
            Err(err) => tracing::warn!(
                path = %token_path,
                error = %err,
                "admin token unavailable; admin plane disabled"
            ),
        }
    } else {
        tracing::info!("admin plane disabled (set [manage].listen to enable)");
    }
    tracing::info!("dtnext ready");

    let runtime_exit = tokio::select! {
        res = dtnext_net::server::serve(listener, clock, state.clone(), assets, plugin_delivery, cfg.client_lua_console) => {
            res.context("http server failed")
        }
        signal = tokio::signal::ctrl_c() => {
            signal.context("listen for Ctrl+C").map(|()| tracing::info!("shutdown signal received"))
        }
        _ = launcher_host::Host::stop_request(desktop_host.as_ref()) => {
            tracing::info!("confirmed desktop shutdown");
            Ok(())
        }
        _ = launcher_input_closed(args.history_parent_stdin || args.launcher_stdin || args.launcher_import_parent) => {
            tracing::info!("launcher closed its input pipe");
            Ok(())
        }
    };
    if let Some(tx) = manage_shutdown {
        let _ = tx.send(());
    }
    listener_tasks.shutdown().await;
    let shutdown = tokio::task::spawn_blocking(move || {
        let admin_panicked = manage_thread.is_some_and(|join| join.join().is_err());
        state.router.shutdown()?;
        anyhow::ensure!(!admin_panicked, "admin thread panicked");
        Ok::<_, anyhow::Error>(())
    }).await.context("shard shutdown task failed").and_then(|result| result);
    if let Err(error) = shutdown {
        return match runtime_exit {
            Ok(()) => Err(error),
            Err(cause) => Err(error.context(format!("server also failed: {cause:#}"))),
        };
    }
    if runtime_exit.is_ok() {
        if let Some(host) = &desktop_host {
            if let Some((maxed, package)) = desktop_stamp.as_ref() {
                if let Err(error) = desktop_recovery::stamp(&std::env::current_dir()?.canonicalize()?,
                    *maxed, args.resource_release.as_deref().unwrap_or_default(), package) {
                    tracing::warn!(%error, "snapshot saved; no matching offline package marker");
                }
            }
            host.record("stopped.json")?;
        }
    }
    tracing::info!("dtnext stopped");
    runtime_exit
    }.await;
    match runtime_result {
        Err(error) if _logging.is_some() => {
            tracing::error!(error = %dtnext_log::sanitize(&format!("{error:#}")), "server runtime failed");
            Err(error.context(LoggedFailure))
        }
        other => other,
    }
}
