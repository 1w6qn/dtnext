use anyhow::Context;
use clap::Parser;
use dtnext_core::{Clock, Config};
use tokio::net::TcpListener;

#[derive(Debug, Parser)]
#[command(name = "dtnext", version, about = "DoctorateNext game server (M0)")]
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
    /// 导入的旧存档 JSON（user 全量对象）作为玩家初始状态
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

    init_tracing(&cfg.log.filter);
    tracing::info!(
        listen = %listen,
        shards = cfg.shards,
        auth_mode = %cfg.auth_mode,
        frozen_time = ?frozen,
        "dtnext starting"
    );

    let listener = TcpListener::bind(&listen)
        .await
        .with_context(|| format!("bind {listen}"))?;
    let seed_save = args.seed_save.clone().or_else(|| cfg.seed_save.clone());
    let player = match &seed_save {
        Some(path) => {
            let bytes = std::fs::read(path)
                .with_context(|| format!("read seed save: {path}"))?;
            dtnext_state::PlayerState::from_save_json(&bytes)
                .with_context(|| format!("import seed save: {path}"))?
        }
        None => dtnext_state::PlayerState::default_minimal(),
    };
    let shards = if cfg.shards == 0 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).max(1)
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
            Some(std::sync::Arc::new(pkg))
        }
        None => None,
    };
    let router =
        dtnext_shard::ShardRouter::spawn(shards, &cfg.server_uid, player, log_dir, package)
            .context("spawn shard runtime")?;
    tracing::info!(shards = shards, "shard runtime ready");
    let state = std::sync::Arc::new(dtnext_net::ServerState::new(
        cfg.server_uid.clone(),
        cfg.dev_secret.clone(),
        cfg.major_version.clone(),
        router,
    ));
    let clock = Clock::new(frozen);
    tracing::info!("dtnext ready");

    tokio::select! {
        res = dtnext_net::server::serve(listener, clock, state) => {
            res.context("http server failed")?;
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown signal received");
        }
    }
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