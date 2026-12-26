use anyhow::Context;
use clap::Parser;
use cli::Args;
use dtnext_config::{clock::Clock, Config};
use std::path::Path;

mod activity_history;
mod cli;
mod clock_sandbox;
mod desktop_recovery;
mod launcher_host;
mod listeners;
mod management;
mod resources;
mod save_overview;
mod startup;
mod version_test_account;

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

#[tokio::main]
async fn run_server() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.inspect_rlv2_data {
        println!("{}", dtnext_shard::RuleCatalogs::load_rlv2()?.inspect());
        return Ok(());
    }
    if let Some(request) = args.desktop_snapshot.as_deref() {
        return desktop_recovery::run(request);
    }
    if let Some(path) = args.preview_player_import.as_deref() {
        return preview_player_import(path);
    }
    let desktop_host = args
        .launcher_slot
        .as_deref()
        .map(|slot| -> anyhow::Result<_> {
            launcher_host::Host::start(
                slot,
                args.config
                    .as_deref()
                    .context("missing desktop config")?
                    .as_ref(),
                args.resource_release
                    .as_deref()
                    .context("missing desktop release")?,
            )
        })
        .transpose()?;
    if let Some(path) = &args.export_save_replay {
        return save_overview::export_replay(
            path,
            &args.snapshot_uid,
            args.replay_stage.as_deref().context("未指定录像关卡")?,
            args.replay_record.as_deref(),
            args.replay_resources.as_deref(),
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
    let cfg = match &args.config {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("read config file: {path}"))?;
            Config::from_toml(&text)?
        }
        None => Config::default(),
    };
    if args.provision_account {
        anyhow::ensure!(
            args.frozen_time.is_none() && cfg.frozen_time.is_none(),
            "测试时钟不能创建或更改正式账号"
        );
        anyhow::ensure!(
            validate_auth(&cfg)? == dtnext_net::AuthMode::Managed,
            "provisioning requires managed auth"
        );
        let accounts = cfg
            .user_accounts
            .as_ref()
            .context("missing account config")?;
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
    let custom_content_path = args
        .custom_content
        .as_ref()
        .or(cfg.custom_content_path.as_ref())
        .cloned();
    if args.export_gacha_catalog {
        let dir = args.package.as_deref().context("未指定内容包或发行目录")?;
        let (package, release) = resources::open_history_source(dir)?;
        return management::catalog::export_pools(&package, release.as_ref());
    }
    if args.inspect_stage_drops {
        return inspect_stage_drops(&args, custom_content_path.as_deref());
    }
    if args.check_custom_content {
        return check_custom_content(&args, custom_content_path.as_deref());
    }
    startup::run(&args, cfg, custom_content_path, desktop_host).await
}

fn validate_auth(cfg: &Config) -> anyhow::Result<dtnext_net::AuthMode> {
    let mode = dtnext_net::AuthMode::parse(&cfg.auth_mode)
        .context("auth_mode 必须为 single、dev 或 managed")?;
    if mode == dtnext_net::AuthMode::Managed {
        anyhow::ensure!(
            cfg.user_accounts.is_some(),
            "managed 模式需要 [user_accounts]"
        );
        anyhow::ensure!(cfg.log_dir.is_some(), "managed 模式需要 log_dir");
    }
    Ok(mode)
}

fn inspect_stage_drops(args: &Args, custom_content_path: Option<&Path>) -> anyhow::Result<()> {
    let dir = args.package.as_deref().context("未指定内容包或资源发行")?;
    let package = resources::with_custom_content(
        resources::open_history_source(dir)?.0,
        custom_content_path,
    )?;
    let patterns = dtnext_shard::RuleCatalogs::load_drops()?;
    package.bind_rule_inputs(vec![patterns.clone()])?;
    let now = Clock::new(args.frozen_time).server_time_seconds();
    let stages: Vec<_> = args
        .drop_stage
        .iter()
        .map(|id| {
            if id == "*" {
                dtnext_rules::battle::drop_patterns::audit(&patterns, &package, now)
            } else {
                dtnext_rules::battle::drop_patterns::explain(&patterns, &package, id.trim(), now)
            }
        })
        .collect();
    println!(
        "{}",
        serde_json::json!({
            "clientVersion": package.release.as_ref().and_then(|r| r.client_version.as_deref()),
            "businessTime": now, "stages": stages
        })
    );
    Ok(())
}

fn check_custom_content(args: &Args, custom_content_path: Option<&Path>) -> anyhow::Result<()> {
    let dir = args
        .package
        .as_deref()
        .context("--check-custom-content 需要 --package")?;
    let path = custom_content_path
        .context("--check-custom-content 需要 --custom-content 或 custom_content_path")?;
    let package = resources::with_custom_content(resources::open_package(dir)?, Some(path))?;
    let (hash, rows) = package
        .custom_content_summary()
        .context("自定义内容未加载")?;
    println!(
        "{}",
        serde_json::json!({
            "contentHash": package.content_hash,
            "customContentHash": hash,
            "rows": rows,
        })
    );
    Ok(())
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
