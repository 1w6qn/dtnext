use anyhow::Context;
use clap::Parser;
use dtnext_core::{Clock, Config};
use std::path::Path;
use std::sync::Arc;
use tokio::net::TcpListener;

mod activity_history;
mod version_test_account;
mod manage_backend;
mod manage_catalog;
mod resources;

fn history_selection<'a>(args: &'a Args, history: &'a activity_history::History<'_>, time: i64)
    -> Option<dtnext_net::assets::history::Selection<'a>>
{
    use dtnext_core::config::AssetPlatform;
    let platform = match args.history_assets.as_deref()? {
        "windows" => AssetPlatform::Windows,
        "android" => AssetPlatform::Android,
        "ios" => AssetPlatform::Ios,
        _ => unreachable!("validated history platform"),
    };
    let (activity, start, through) = history.asset_window(time);
    Some(dtnext_net::assets::history::Selection {
        root: args.history_asset_root.as_deref().unwrap_or(std::path::Path::new(
            "data/resource-cache/resource-history"
        )),
        platform, activity, start, through,
        exact: args.history_resource_version.as_deref(),
    })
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
struct Args {
    /// 配置文件路径（TOML）；缺省使用内置默认值
    #[arg(long, short = 'c')]
    config: Option<String>,
    /// 离线校验主配置字段及静态约束，不启动、不访问数据文件或环境凭据。
    #[arg(long, requires = "config", conflicts_with_all = ["listen", "frozen_time", "seed_save", "package", "prepare_resources", "resource_release", "asset_profile", "check_asset_distribution"])]
    check_config: bool,
    /// 覆盖监听地址（如 127.0.0.1:8443）
    #[arg(long)]
    listen: Option<String>,
    /// 冻结业务时钟（Unix 秒），用于对比/回放
    #[arg(long, conflicts_with = "history_activity")]
    frozen_time: Option<i64>,
    /// 导入的旧存档 JSON（user 全量对象）作为每个玩家的初始状态模板
    #[arg(long)]
    seed_save: Option<String>,
    /// 内容包目录（pkg/<content_hash>/），缺省读配置
    #[arg(long)]
    package: Option<String>,
    /// 自定义内容 JSON，优先于主配置的 custom_content_path。
    #[arg(long, conflicts_with_all = ["history_list", "history_activity", "check_config", "prepare_resources", "check_asset_distribution"])]
    custom_content: Option<std::path::PathBuf>,
    /// 用 --package 离线校验自定义内容并输出 JSON。
    #[arg(long, requires = "package", conflicts_with_all = [
        "history_list", "history_activity", "check_config", "prepare_resources", "resource_release",
        "check_asset_distribution", "asset_profile", "launcher_stdin", "listen", "seed_save", "frozen_time"
    ])]
    check_custom_content: bool,
    /// 列出指定内容包中的历史活动时间表，不启动服务。
    #[arg(long, requires = "package", conflicts_with_all = ["history_activity", "config", "listen", "seed_save", "frozen_time", "asset_profile", "check_asset_distribution"])]
    history_list: bool,
    /// 将历史活动目录输出为 JSON，供本机启动器读取。
    #[arg(long, requires = "history_list")]
    history_list_json: bool,
    /// 使用指定历史活动期次启动一个独立本机服务器（需要 --package）。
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
    /// 命名漫游存档槽；用新槽可回到更早日期。
    #[arg(long, requires = "history_activity")]
    history_slot: Option<String>,
    /// 漫游存档根目录（默认 run/activity-history）。
    #[arg(long, requires = "history_activity")]
    history_root: Option<std::path::PathBuf>,
    /// 为历史漫游按期次自动匹配客户端资源，并按需从原 CDN 补齐缺档。
    #[arg(long, requires = "history_activity", conflicts_with = "asset_profile",
        value_parser = ["windows", "android", "ios"])]
    history_assets: Option<String>,
    /// 历史 CDN 归档目录（按平台组织，含 index.csv）。
    #[arg(long, requires = "history_assets")]
    history_asset_root: Option<std::path::PathBuf>,
    /// 在归档中指定确切的历史 CDN 版本，不允许晚于所选期次。
    #[arg(long, requires = "history_assets")]
    history_resource_version: Option<String>,
    /// 检查漫游期次、存档时钟和清单，不启动服务。
    #[arg(long, requires_all = ["history_activity", "history_assets"], conflicts_with_all = ["listen", "seed_save", "history_roster", "history_parent_stdin"])]
    history_check: bool,
    /// 只检查本地已缓存的历史清单，不下载或写入。
    #[arg(long, requires = "history_check")]
    history_cache_only: bool,
    /// 给新漫游槽提供只包含拥有干员 ID 的 JSON 数组。
    #[arg(long, requires = "history_activity", conflicts_with = "seed_save")]
    history_roster: Option<std::path::PathBuf>,
    /// 启动器持有 stdin；关闭管道时正常停服。
    #[arg(long, requires = "history_activity")]
    history_parent_stdin: bool,
    /// 普通服务由本机启动器托管；输入管道关闭后写快照并正常停服。
    #[arg(long, requires = "config", conflicts_with_all = ["check_config", "prepare_resources", "check_asset_distribution"])]
    launcher_stdin: bool,
    /// 准备并检查候选资源发布，输出 JSON；不切 current、不启动服务。
    #[arg(long, requires = "config", conflicts_with_all = ["resource_release", "history_list", "history_activity", "check_asset_distribution", "listen", "seed_save", "frozen_time"])]
    prepare_resources: bool,
    /// 准备时锁定 resVersion，拒绝意外的上游换版。
    #[arg(long, requires = "prepare_resources")]
    expect_res_version: Option<String>,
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

fn load_package(dir: &Path, custom_content_path: Option<&Path>) -> anyhow::Result<dtnext_data::Package> {
    let package = dtnext_data::Package::open(dir)
        .with_context(|| format!("open package: {}", dir.display()))?;
    match custom_content_path {
        Some(path) => package.with_custom_content(path)
            .with_context(|| format!("load custom content: {}", path.display())),
        None => Ok(package),
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let mut cfg = match &args.config {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("read config file: {path}"))?;
            Config::from_toml(&text)?
        }
        None => Config::default(),
    };
    for warning in cfg.warnings() {
        eprintln!("配置提示：{warning}");
    }
    if args.check_config {
        validate_auth(&cfg)?;
        println!("配置校验通过（未加载运行数据或启动服务）");
        return Ok(());
    }
    let custom_content_path = args.custom_content.as_ref().or(cfg.custom_content_path.as_ref()).cloned();
    if args.check_custom_content {
        let dir = args.package.as_deref().context("--check-custom-content 需要 --package")?;
        let path = custom_content_path.as_deref()
            .context("--check-custom-content 需要 --custom-content 或 custom_content_path")?;
        let package = load_package(Path::new(dir), Some(path))?;
        let (hash, rows) = package.custom_content_summary().context("自定义内容未加载")?;
        println!("{}", serde_json::json!({
            "contentHash": package.content_hash,
            "customContentHash": hash,
            "rows": rows,
        }));
        return Ok(());
    }
    let history_package = if args.history_list || args.history_activity.is_some() {
        let dir = args.package.as_deref().context("历史活动需要 --package")?;
        Some(Arc::new(dtnext_data::Package::open(dir).with_context(|| format!("open package: {dir}"))?))
    } else {
        None
    };
    let today = Clock::new(None).server_time_seconds();
    if args.history_list {
        return activity_history::list(history_package.as_deref().expect("history package"), today, args.history_list_json);
    }
    let history = args.history_activity.as_ref().zip(history_package.as_deref())
        .map(|(activity, package)| activity_history::History::open(
            package, activity, today, args.history_at, args.history_day, args.history_rewards,
        )).transpose()?;
    let history_root = args.history_root.as_deref().unwrap_or(std::path::Path::new("run/activity-history"));
    let history_slot = args.history_slot.as_deref().unwrap_or("default");
    if args.history_check {
        let history = history.as_ref().context("history activity required")?;
        let package = history_package.as_deref().context("history package required")?;
        let (time, saved) = history.inspect(package, history_root, history_slot)?;
        let selection = history_selection(&args, history, time).context("history asset platform required")?;
        let assets = dtnext_net::assets::history::check(selection, args.history_cache_only).await?;
        println!("{}", serde_json::json!({
            "activity": args.history_activity, "slot": history_slot, "time": time,
            "savedTime": saved, "contentHash": package.content_hash, "assets": assets,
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
            args.package.as_deref(),
            cfg.package.as_deref(),
            cfg.asset_distribution.as_ref(),
        ).await;
    }
    if !args.asset_conflicts {
        init_tracing(&cfg.log.filter);
    }
    let release_config = cfg.resource_update.as_ref().cloned().map(|mut config| {
        if args.check_asset_distribution {
            config.on_start = false;
        }
        config
    });
    let resource_release = resources::prepare(release_config.as_ref(), args.resource_release.as_deref()).await?;
    let mut assets = cfg.asset_distribution.as_ref().map(|asset_config| {
        resources::distribution(asset_config, resource_release.as_ref()).map(Arc::new)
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
    }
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
    if auth_mode == dtnext_net::AuthMode::Managed {
        anyhow::ensure!(listener.local_addr()?.ip().is_loopback(), "managed accounts require a loopback HTTP listener behind a TLS reverse proxy");
    }
    let seed_save = args.seed_save.clone().or_else(|| cfg.seed_save.clone());
    let mut seed = match &seed_save {
        Some(path) => {
            let bytes = std::fs::read(path).with_context(|| format!("read seed save: {path}"))?;
            // 启动即校验，避免每个玩家首次登录才暴露坏存档。
            dtnext_state::PlayerState::from_save_json(&bytes)
                .with_context(|| format!("import seed save: {path}"))?;
            tracing::info!(path = %path, bytes = bytes.len(), "player seed loaded");
            dtnext_shard::PlayerSeed::Json(Arc::new(bytes))
        }
        None => {
            tracing::info!("no seed_save configured; using minimal player state");
            dtnext_shard::PlayerSeed::Minimal
        }
    };
    let shards = if cfg.shards == 0 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1)
    } else {
        cfg.shards.max(1)
    };
    let log_dir = cfg.log_dir.clone().map(std::path::PathBuf::from);
    let package_dir = resources::package_path(
        args.package.as_deref(),
        cfg.package.as_deref(),
        resource_release.as_ref(),
    )?;
    let package = match (&package_dir, history_package.clone()) {
        (_, Some(package)) => Some(package),
        (Some(dir), None) => {
            let pkg = load_package(dir, custom_content_path.as_deref())?;
            let (classes, enums) = pkg.schema_stats();
            tracing::info!(
                tables = pkg.table_count(),
                classes,
                enums,
                content_hash = %pkg.content_hash,
                "package loaded"
            );
            if let Some((hash, rows)) = pkg.custom_content_summary() {
                tracing::info!(custom_content_hash = %hash, rows, "custom content loaded");
            }
            Some(Arc::new(pkg))
        }
        (None, None) => {
            anyhow::ensure!(custom_content_path.is_none(),
                "自定义内容需要基础内容包，请指定 --package、配置 package 或使用含内容包的资源发布");
            None
        }
    };
    // 配置库：data/ 下的非内容包配置（商店/危机/凭证/寻访详情/邮件种子）首次启动一次性
    // 导入 redb，之后以库为准；外置 JSON 仅作为迁移来源保留。
    let config_path = cfg
        .config_path
        .clone()
        .unwrap_or_else(|| "data/config.redb".to_string());
    let config_store = Arc::new(
        dtnext_store::Store::open(
            std::path::Path::new(&config_path),
            cfg.storage.config_cache_mib * 1024 * 1024,
        )
            .with_context(|| format!("open config store: {config_path}"))?,
    );
    if let Some(history) = &history {
        let time = history.time(&config_store)?;
        if let dtnext_shard::PlayerSeed::Json(bytes) = &seed {
            let mut player = dtnext_state::PlayerState::from_save_json(bytes)?;
            let future = player.get_i64(&["status", "lastRefreshTs"]).is_some_and(|ts| ts > time);
            anyhow::ensure!(!future, "种子存档晚于所选历史时间；请用当期存档或省略 --seed-save");
        }
        if let Some(selection) = history_selection(&args, history, time) {
            let activity = selection.activity;
            let distribution = dtnext_net::assets::history::load(selection).await?;
            tracing::info!(%activity, version = %distribution.active, "historical assets ready");
            assets = Some(Arc::new(distribution));
        }
        let package = history_package.as_deref().context("history package required")?;
        if let Some(roster_seed) = activity_history::roster_seed(&config_store, args.history_roster.as_deref(), package, time)? {
            seed = roster_seed;
        }
        frozen = Some(time);
    }
    let shop_dir = cfg
        .shop_path
        .clone()
        .unwrap_or_else(|| "data/shop".to_string());
    let crisis_v1_source = cfg
        .crisis_v1_path
        .clone()
        .unwrap_or_else(|| "data/crisis".to_string());
    let crisis_v2_source = cfg
        .crisis_v2_path
        .clone()
        .unwrap_or_else(|| "data/crisisV2".to_string());
    let voucher_file = cfg
        .voucher_path
        .clone()
        .unwrap_or_else(|| "data/depot/voucher.json".to_string());
    let gacha_detail_file = cfg
        .gacha_detail_path
        .clone()
        .unwrap_or_else(|| "data/gacha/gacha_detail_table.json".to_string());
    let mut imported = 0usize;
    imported += usize::from(dtnext_shard::import_switch_releases(
        &config_store,
        &cfg.system_content.switch_releases_path,
    )?);
    imported += config_store.config_import_dir(std::path::Path::new(&shop_dir), "shop/")?;
    imported +=
        config_store.config_import_dir(std::path::Path::new(&crisis_v1_source), "crisis/")?;
    imported +=
        config_store.config_import_dir(std::path::Path::new(&crisis_v2_source), "crisisV2/")?;
    imported += usize::from(
        config_store
            .config_import_file(std::path::Path::new(&voucher_file), "depot/voucher.json")?,
    );
    imported += usize::from(config_store.config_import_file(
        std::path::Path::new(&gacha_detail_file),
        "gacha/gacha_detail_table.json",
    )?);
    imported += usize::from(dtnext_shard::import_system_marquee(
        &config_store,
        &cfg.system_content.marquee_path,
    )?);
    imported += usize::from(dtnext_shard::import_server_notice(
        &config_store,
        &cfg.system_content.notice_path,
    )?);
    if let Some(seed_file) = cfg.mail_seed_file.as_deref() {
        imported += usize::from(
            config_store.config_import_file(std::path::Path::new(seed_file), "mail/seed.json")?,
        );
    }
    if let Some(release) = &resource_release {
        let updated = config_store
            .config_apply_release(&release.id, &release.configs)
            .with_context(|| format!("apply resource release {} to config store", release.id))?;
        tracing::info!(release = %release.id, updated, "resource config release ready");
    }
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
    let pay_orders_path = cfg
        .pay_orders_path
        .clone()
        .unwrap_or_else(|| "data/pay/orders.json".to_string());
    let shop_free_cash = cfg.shop_free_cash_purchase;
    let manage_package = package.clone();
    let options = dtnext_shard::ShardOptions {
        log_dir,
        autochess_hidden_boss: cfg.autochess_hidden_boss.clone(),
        autochess_season_path: cfg.autochess_season_path.as_ref().map(std::path::PathBuf::from),
        autochess_regulation_path: cfg.autochess_regulation_path.as_ref().map(std::path::PathBuf::from),
        package,
        stage_drop_patterns_path: cfg.stage_drop_patterns_path.map(std::path::PathBuf::from),
        config: Some(config_store.clone()),
        rlv2_map_path: cfg.rlv2_map_path.map(std::path::PathBuf::from),
        rlv2_pool_path: cfg.rlv2_pool_path.map(std::path::PathBuf::from),
        max_players_per_shard: cfg.max_players_per_shard.max(1),
        max_hot_players_per_shard: cfg.max_hot_players_per_shard,
        snapshot_interval_ms: cfg.snapshot_interval_ms,
        cache_mib: cfg.storage.shard_cache_mib,
        shard_database: cfg.storage.shard_database,
        require_storage_on_start: cfg.storage.require_shard_storage_on_start,
        specialization_time_zero: cfg.specialization_time_zero,
        shop_free_cash,
        purchase_restrictions: std::sync::Arc::new(cfg.purchase_restrictions.clone()),
        pay_orders_path: Some(std::path::PathBuf::from(pay_orders_path)),
        crisis_v1_season,
        crisis_v2_season,
        crisis_v2_start_ts: cfg.crisis_v2_start_ts,
        rune_archive_day: cfg.rune_archive_day,
        mail_legacy_path: Some(std::path::PathBuf::from(
            cfg.mail_path
                .clone()
                .unwrap_or_else(|| "data/mails.json".to_string()),
        )),
    };
    let router =
        dtnext_shard::ShardRouter::spawn(shards, seed, options).context("spawn shard runtime")?;
    if test_root.is_some() {
        let release = resource_release.as_ref().context("版本测试发布未加载")?;
        let package = manage_package.as_deref().context("版本测试内容包未加载")?;
        let created = version_test_account::create(&router, &cfg.server_uid, package,
            Clock::new(frozen).server_time_seconds()).await.context("准备版本测试账号")?;
        tracing::info!(release = %release.id, uid = %cfg.server_uid, created, "版本测试账号就绪");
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
    let social = dtnext_net::SocialStore::open(&social_path)
        .with_context(|| format!("open social state: {social_path}"))?;
    // 旧 data/social.json 首次启动一次性导入控制面库；之后以库为准。
    // 旧 JSON 损坏/不可读时拒绝启动（与旧实现「文件损坏 fail-fast」一致），不静默丢社交关系。
    let imported = if history.is_none() && test_root.is_none() {
        social.import_legacy("data/social.json").context("import legacy social state: data/social.json")?
    } else {
        false
    };
    if imported {
        tracing::info!(path = %social_path, "legacy social json imported into state db");
    }
    tracing::info!(path = %social_path, "social state ready");
    // 服务端 HTTP 抓包环：管理控制台「抓包」页的数据源；有界、不落盘（dtnext-net::capture）。
    let capture = dtnext_net::capture::Capture::new(
        cfg.capture.capacity,
        cfg.capture.max_body_bytes,
    );
    let backend = manage_backend::RouterBackend::new(&router, capture.clone());
    let arkhub_listener = match dtnext_net::arkhub::bind(listener.local_addr()?.ip(), cfg.arkhub_listen.as_deref()).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "ArkHub TCP listener unavailable");
            None
        }
    };
    let arkhub_port = arkhub_listener.as_ref().map(|listener| listener.local_addr().map(|addr| addr.port())).transpose()?.unwrap_or_default();
    let autochess_listener = match dtnext_net::autochess::bind(listener.local_addr()?.ip(), cfg.autochess_listen.as_deref()).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "AutoChess TCP listener unavailable");
            None
        }
    };
    let autochess_port = autochess_listener.as_ref()
        .map(|listener| listener.local_addr().map(|addr| addr.port())).transpose()?;
    let enemy_duel_listener = match dtnext_net::enemy_duel::bind(
        listener.local_addr()?.ip(),
        cfg.enemy_duel_listen.as_deref(),
    ).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "EnemyDuel TCP listener unavailable");
            None
        }
    };
    let enemy_duel_port = enemy_duel_listener.as_ref()
        .map(|listener| listener.local_addr().map(|addr| addr.port())).transpose()?;
    let multiplay_listener = match dtnext_net::multiplay::bind(
        listener.local_addr()?.ip(), cfg.multiplay_listen.as_deref(),
    ).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "Multiplay TCP listener unavailable");
            None
        }
    };
    let multiplay_port = multiplay_listener.as_ref()
        .map(|listener| listener.local_addr().map(|addr| addr.port())).transpose()?;
    let multiplay_v3_listener = match dtnext_net::multiplay_v3::bind(
        listener.local_addr()?.ip(), cfg.multiplay_v3_listen.as_deref(),
    ).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "MultiplayV3 TCP listener unavailable");
            None
        }
    };
    let multiplay_v3_port = multiplay_v3_listener.as_ref()
        .map(|listener| listener.local_addr().map(|addr| addr.port())).transpose()?;
    let state = Arc::new(dtnext_net::ServerState::new(
        cfg.server_uid.clone(),
        cfg.dev_secret.clone(),
        cfg.major_version.clone(),
        auth_mode,
        router,
        social,
        capture,
    ).with_user_accounts(cfg.user_accounts.as_ref())?
        .with_arkhub(arkhub_port, cfg.arkhub_host.clone())
        .with_arkhub_pixel_review(cfg.arkhub_pixel_review_token_env.as_deref(), cfg.arkhub_pixel_public_origin.as_deref())?
        .with_autochess(autochess_port, cfg.autochess_host.clone())
        .with_enemy_duel(enemy_duel_port, cfg.enemy_duel_host.clone())
        .with_multiplay(multiplay_port, cfg.multiplay_host.clone())
        .with_multiplay_policy(cfg.multiplay_policy)
        .context("open configured multiplayer diagnostic directory")?
        .with_multiplay_v3(multiplay_v3_port, cfg.multiplay_v3_host.clone())
        .with_survey_urls(&cfg.survey_urls)?
        .with_building_emoji_catalog(&cfg.building_emoji_catalog)?
        .with_external_pay(cfg.external_pay.as_ref(), cfg.log_dir.is_some(), cfg.shop_free_cash_purchase)?);
    if let Some(dir) = history_dir {
        let time = frozen.expect("validated history clock");
        activity_history::save_clock(&config_store, time)?;
        tracing::info!(activity = ?args.history_activity, frozen_time = time, work_dir = %dir.display(),
            address = %listener.local_addr()?, "history roam ready");
    }
    let clock = Clock::new(frozen);
    let arkhub_task = arkhub_listener.map(|listener| {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(error) = dtnext_net::arkhub::serve(listener, clock, state).await {
                tracing::warn!(%error, "ArkHub TCP listener stopped");
            }
        })
    });
    let autochess_task = autochess_listener.map(|listener| {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(error) = dtnext_net::autochess::serve(listener, clock, state).await {
                tracing::warn!(%error, "AutoChess TCP listener stopped");
            }
        })
    });

    let enemy_duel_task = enemy_duel_listener.map(|listener| {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(error) = dtnext_net::enemy_duel::serve(listener, clock, state).await {
                tracing::warn!(%error, "EnemyDuel TCP listener stopped");
            }
        })
    });
    let multiplay_task = multiplay_listener.map(|listener| {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(error) = dtnext_net::multiplay::serve(listener, clock, state).await {
                tracing::warn!(%error, "Multiplay TCP listener stopped");
            }
        })
    });
    let multiplay_v3_task = multiplay_v3_listener.map(|listener| {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(error) = dtnext_net::multiplay_v3::serve(listener, clock, state).await {
                tracing::warn!(%error, "MultiplayV3 TCP listener stopped");
            }
        })
    });

    // 管理面：独立 OS 线程 + 独立 current_thread runtime。绑定/配置文件失败只禁用管理面，
    // 不影响游戏面（与 docs/gui-design.md §5.1 一致）。
    let admin_listen = cfg
        .admin_listen
        .clone()
        .or_else(|| cfg.manage.listen.clone());
    let mut manage_shutdown = None;
    let mut manage_thread = None;
    if let Some(addr) = admin_listen {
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
                // 把实际绑定地址回填进上下文：/config 展示的是真实监听地址，
                // 而不是可能为空的 [manage].listen（admin_listen 覆盖时）。
                let mut manage_cfg = cfg.manage.clone();
                manage_cfg.listen = Some(addr.clone());
                let mut ctx = dtnext_manage::ManageContext::new(
                    manage_cfg,
                    backend,
                    token,
                    env!("CARGO_PKG_VERSION").to_string(),
                );
                ctx.clock = clock;
                let game_address = listener.local_addr()?;
                if cfg.client_lua_console && cfg.manage.lua_console_write
                    && game_address.ip() == std::net::Ipv4Addr::LOCALHOST
                {
                    ctx.lua_console_game_port = Some(game_address.port());
                }
                if let Some(package) = manage_package.as_deref() {
                    ctx.catalog = manage_catalog::from_package(package);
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
        tracing::info!("admin plane disabled (set admin_listen or [manage].listen to enable)");
    }
    tracing::info!("dtnext ready");

    tokio::select! {
        res = dtnext_net::server::serve(listener, clock, state.clone(), assets, plugin_delivery, cfg.client_lua_console) => {
            res.context("http server failed")?;
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown signal received");
        }
        _ = launcher_input_closed(args.history_parent_stdin || args.launcher_stdin) => {
            tracing::info!("launcher closed its input pipe");
        }
    }
    // 优雅关停：所有分片写最终快照并关闭 WAL（kill -9 时则依赖周期快照 + WAL 重放）。
    // 先停管理面（停止接受新请求），再让分片写最终快照。
    if let Some(tx) = manage_shutdown.take() {
        let _ = tx.send(());
    }
    if let Some(join) = manage_thread.take() {
        let _ = join.join();
    }
    if let Some(task) = arkhub_task {
        task.abort();
    }
    if let Some(task) = autochess_task {
        task.abort();
    }
    if let Some(task) = enemy_duel_task {
        task.abort();
        let _ = task.await;
    }
    if let Some(task) = multiplay_task {
        task.abort();
        let _ = task.await;
    }
    if let Some(task) = multiplay_v3_task {
        task.abort();
        let _ = task.await;
    }
    let shutdown_state = state.clone();
    let _ = tokio::task::spawn_blocking(move || shutdown_state.shutdown()).await;
    tracing::info!("dtnext stopped");
    Ok(())
}

fn init_tracing(filter: &str) {
    use tracing_subscriber::filter::EnvFilter;
    let filter = EnvFilter::try_new(filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}
