use anyhow::Context;
use clap::Parser;
use dtnext_core::{Clock, Config};
use std::sync::Arc;
use tokio::net::TcpListener;

#[derive(Debug, Parser)]
#[command(name = "dtnext", version, about = "DoctorateNext game server (M1)")]
struct Args {
    /// 配置文件路径（TOML）；缺省使用内置默认值
    #[arg(long, short = 'c')]
    config: Option<String>,
    /// 覆盖监听地址（如 127.0.0.1:8443）
    #[arg(long)]
    listen: Option<String>,
    /// 冻结业务时钟（Unix 秒），用于对比/回放
    #[arg(long)]
    frozen_time: Option<i64>,
    /// 导入的旧存档 JSON（user 全量对象）作为每个玩家的初始状态模板
    #[arg(long)]
    seed_save: Option<String>,
    /// 内容包目录（pkg/<content_hash>/），缺省读配置
    #[arg(long)]
    package: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let cfg = match &args.config {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("read config file: {path}"))?;
            Config::from_toml(&text)?
        }
        None => Config::default(),
    };
    let listen = args.listen.clone().unwrap_or_else(|| cfg.listen.clone());
    let frozen = args.frozen_time.or(cfg.frozen_time);
    let auth_mode = dtnext_net::AuthMode::parse(&cfg.auth_mode).with_context(|| {
        format!(
            "auth_mode {:?} is not implemented (M1 supports \"single\" and \"dev\")",
            cfg.auth_mode
        )
    })?;

    init_tracing(&cfg.log.filter);
    tracing::info!(
        listen = %listen,
        shards = cfg.shards,
        auth_mode = %cfg.auth_mode,
        max_players_per_shard = cfg.max_players_per_shard,
        snapshot_interval_ms = cfg.snapshot_interval_ms,
        frozen_time = ?frozen,
        "dtnext starting"
    );

    let listener = TcpListener::bind(&listen)
        .await
        .with_context(|| format!("bind {listen}"))?;
    let seed_save = args.seed_save.clone().or_else(|| cfg.seed_save.clone());
    let seed = match &seed_save {
        Some(path) => {
            let bytes = std::fs::read(path)
                .with_context(|| format!("read seed save: {path}"))?;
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
    let package_dir = args.package.clone().or_else(|| cfg.package.clone());
    let package = match &package_dir {
        Some(dir) => {
            let pkg = dtnext_data::Package::open(dir)
                .with_context(|| format!("open package: {dir}"))?;
            let (classes, enums) = pkg.schema_stats();
            tracing::info!(
                tables = pkg.table_count(),
                classes,
                enums,
                content_hash = %pkg.content_hash,
                "package loaded"
            );
            Some(Arc::new(pkg))
        }
        None => None,
    };
    let voucher_path = cfg
        .voucher_path
        .clone()
        .unwrap_or_else(|| "data/depot/voucher.json".to_string());
    let voucher_path = if std::path::Path::new(&voucher_path).is_file() {
        tracing::info!(path = %voucher_path, "voucher table configured");
        Some(std::path::PathBuf::from(voucher_path))
    } else {
        tracing::warn!(
            path = %voucher_path,
            "voucher table missing; char voucher pools disabled"
        );
        None
    };
    let shop_path = cfg
        .shop_path
        .clone()
        .unwrap_or_else(|| "data/shop".to_string());
    let shop_path = if std::path::Path::new(&shop_path).is_dir() {
        tracing::info!(path = %shop_path, "shop static tables configured");
        Some(std::path::PathBuf::from(shop_path))
    } else {
        tracing::warn!(
            path = %shop_path,
            "shop static table dir missing; shop lists disabled"
        );
        None
    };
    let crisis_v1_dir = cfg
        .crisis_v1_path
        .clone()
        .unwrap_or_else(|| "data/crisis".to_string());
    let crisis_v1_dir = if std::path::Path::new(&crisis_v1_dir).is_dir() {
        tracing::info!(path = %crisis_v1_dir, "crisis V1 static tables configured");
        Some(std::path::PathBuf::from(crisis_v1_dir))
    } else {
        tracing::warn!(
            path = %crisis_v1_dir,
            "crisis V1 static dir missing; crisis endpoints degrade"
        );
        None
    };
    let crisis_v2_dir = cfg
        .crisis_v2_path
        .clone()
        .unwrap_or_else(|| "data/crisisV2".to_string());
    let crisis_v2_dir = if std::path::Path::new(&crisis_v2_dir).is_dir() {
        tracing::info!(path = %crisis_v2_dir, "crisis V2 static tables configured");
        Some(std::path::PathBuf::from(crisis_v2_dir))
    } else {
        tracing::warn!(
            path = %crisis_v2_dir,
            "crisis V2 static dir missing; crisis endpoints degrade"
        );
        None
    };
    let crisis_v1_season = cfg
        .crisis_v1_season
        .clone()
        .unwrap_or_else(|| "cc1".to_string());
    let crisis_v2_season = cfg
        .crisis_v2_season
        .clone()
        .unwrap_or_else(|| "cc1".to_string());
    let gacha_detail_path = cfg
        .gacha_detail_path
        .clone()
        .unwrap_or_else(|| "data/gacha/gacha_detail_table.json".to_string());
    let gacha_detail_path = if std::path::Path::new(&gacha_detail_path).is_file() {
        tracing::info!(path = %gacha_detail_path, "gacha detail table configured");
        Some(std::path::PathBuf::from(gacha_detail_path))
    } else {
        tracing::warn!(
            path = %gacha_detail_path,
            "gacha detail table missing; gacha endpoints degrade"
        );
        None
    };
    let pay_orders_path = cfg
        .pay_orders_path
        .clone()
        .unwrap_or_else(|| "data/pay/orders.json".to_string());
    tracing::info!(path = %pay_orders_path, "pay orders file configured");
    let shop_free_cash = cfg.shop_free_cash_purchase;
    let options = dtnext_shard::ShardOptions {
        log_dir,
        package,
        max_players_per_shard: cfg.max_players_per_shard.max(1),
        snapshot_interval_ms: cfg.snapshot_interval_ms,
        specialization_time_zero: cfg.specialization_time_zero,
        voucher_path,
        shop_dir: shop_path,
        shop_free_cash,
        pay_orders_path: Some(std::path::PathBuf::from(pay_orders_path)),
        crisis_v1_dir,
        crisis_v2_dir,
        crisis_v1_season,
        crisis_v2_season,
        gacha_detail_path,
    };
    let router = dtnext_shard::ShardRouter::spawn(shards, seed, options)
        .context("spawn shard runtime")?;
    tracing::info!(
        shards,
        max_players_per_shard = cfg.max_players_per_shard,
        auth_mode = ?auth_mode,
        "shard runtime ready"
    );
    let social_path = cfg
        .social_path
        .clone()
        .unwrap_or_else(|| "data/social.json".to_string());
    let social = dtnext_net::SocialStore::open(&social_path)
        .with_context(|| format!("open social state: {social_path}"))?;
    tracing::info!(path = %social_path, "social state ready");
    let mail_path = cfg
        .mail_path
        .clone()
        .unwrap_or_else(|| "data/mails.json".to_string());
    let mail = dtnext_net::MailStore::open(&mail_path, cfg.mail_seed_file.as_deref())
        .with_context(|| format!("open mail state: {mail_path}"))?;
    tracing::info!(path = %mail_path, seeds = mail.seed_len(), "mail state ready");
    let state = Arc::new(dtnext_net::ServerState::new(
        cfg.server_uid.clone(),
        cfg.dev_secret.clone(),
        cfg.major_version.clone(),
        auth_mode,
        router,
        social,
        mail,
    ));
    let clock = Clock::new(frozen);
    tracing::info!("dtnext ready");

    tokio::select! {
        res = dtnext_net::server::serve(listener, clock, state.clone()) => {
            res.context("http server failed")?;
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown signal received");
        }
    }
    // 优雅关停：所有分片写最终快照并关闭 WAL（kill -9 时则依赖周期快照 + WAL 重放）。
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
