use crate::{
    cli::{Args, LauncherTemplate},
    clock_sandbox,
    launcher_host::Host,
    resources, validate_auth, LoggedFailure,
};
use anyhow::{Context, Result};
use dtnext_config::Config;
use dtnext_net::AuthMode;
use std::path::PathBuf;

mod admin;
mod content;
mod history;
mod network;
mod players;
mod runtime;

struct Launch<'a> {
    args: &'a Args,
    cfg: Config,
    history: Option<history::Roam<'a>>,
    custom_content_path: Option<PathBuf>,
    desktop_host: Option<Host>,
    listen: String,
    frozen: Option<i64>,
    auth_mode: AuthMode,
}

pub(super) async fn run(
    args: &Args,
    mut cfg: Config,
    custom_content_path: Option<PathBuf>,
    desktop_host: Option<Host>,
) -> Result<()> {
    let mut archive = history::Archive::open(args)?;
    let history::Mode::Serve(history) = history::select(args, &mut cfg, archive.as_mut()).await?
    else {
        return Ok(());
    };
    if let Some(path) = &args.asset_profile {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read asset profile: {}", path.display()))?;
        cfg.asset_distribution = Some(
            toml::from_str(&text)
                .with_context(|| format!("parse asset profile: {}", path.display()))?,
        );
    }
    let listen = args.listen.clone().unwrap_or_else(|| cfg.listen.clone());
    let frozen = args.frozen_time.or(cfg.frozen_time);
    let auth_mode = validate_auth(&cfg)?;

    let mut launch = Launch {
        args,
        cfg,
        history,
        custom_content_path,
        desktop_host,
        listen,
        frozen,
        auth_mode,
    };
    launch.validate()?;
    if args.prepare_resources {
        let resource_config = launch
            .cfg
            .resource_update
            .as_ref()
            .context("no resource_update configured")?;
        return resources::prepare_candidate(
            resource_config,
            args.expect_res_version.as_deref(),
            args.resource_game_dir
                .as_deref()
                .zip(args.installed_client_version.as_deref()),
            args.package.as_deref(),
            launch.cfg.package.as_deref(),
            launch.cfg.asset_distribution.as_ref(),
        )
        .await;
    }

    let _clock_lease = launch.prepare_storage()?;
    let logging = if args.asset_conflicts {
        None
    } else {
        Some(dtnext_log::init(launch.cfg.log.clone(), "server")?)
    };

    match launch.serve().await {
        Err(error) if logging.is_some() => {
            tracing::error!(target: "dtnext", error = %dtnext_log::sanitize(&format!("{error:#}")), "server runtime failed");
            Err(error.context(LoggedFailure))
        }
        other => other,
    }
}

impl Launch<'_> {
    fn validate(&self) -> Result<()> {
        let args = self.args;
        let cfg = &self.cfg;
        let test_root = cfg.version_test_account_dir.as_ref();
        if args.claim_earned_record_restoration {
            anyhow::ensure!(
                matches!(args.launcher_template, Some(LauncherTemplate::Maxed)),
                "Record Restoration catch-up requires an existing local maxed slot"
            );
        }
        if args.launcher_template.is_some() || args.launcher_import_parent {
            let slot = args
                .launcher_slot
                .as_deref()
                .context("Missing desktop slot")?;
            let work = std::env::current_dir()?.canonicalize()?;
            let listen: std::net::SocketAddr = self
                .listen
                .parse()
                .context("Invalid local template listener")?;
            anyhow::ensure!(
                slot.starts_with("slot-")
                    && test_root.is_none()
                    && listen.ip().is_loopback()
                    && self.auth_mode == AuthMode::Single
                    && cfg.server_uid == "1"
                    && cfg.external_pay.is_none()
                    && !cfg.shop_free_cash_purchase
                    && cfg.seed_save.is_none()
                    && cfg.package.is_none()
                    && self.custom_content_path.is_none()
                    && cfg.log_dir.as_deref() == Some("state/logs"),
                "Desktop templates require the normal isolated numbered local player store"
            );
            // The normal relative paths must not be redirected before first materialization.
            for rel in ["state", "state/logs"] {
                let expected = work.join(rel);
                anyhow::ensure!(
                    !expected.try_exists()? || expected.canonicalize()? == expected,
                    "Local player state directory is redirected"
                );
            }
        }
        if let Some(root) = test_root {
            let addr: std::net::SocketAddr = self
                .listen
                .parse()
                .context("版本测试服需要数字回环监听地址")?;
            anyhow::ensure!(
                addr.ip().is_loopback() && self.auth_mode == AuthMode::Single,
                "版本测试账号只允许在 single 回环服务启用"
            );
            anyhow::ensure!(
                root.is_absolute() && self.history.is_none(),
                "版本测试账号需要独立绝对路径，不能与历史活动漫游合用"
            );
            anyhow::ensure!(
                args.package.is_none()
                    && cfg.package.is_none()
                    && args.seed_save.is_none()
                    && cfg.seed_save.is_none(),
                "版本测试账号使用已验证的完整发布，不能指定独立 package 或 seed_save"
            );
            anyhow::ensure!(
                self.custom_content_path.is_none(),
                "版本测试账号不能加载自定义内容"
            );
        }

        Ok(())
    }

    fn prepare_storage(&mut self) -> Result<Option<std::fs::File>> {
        let args = self.args;
        let cfg = &mut self.cfg;
        let version_test = cfg.version_test_account_dir.is_some();
        // Historical slots have their own package/time validation and their own storage tree.
        let lease = if self.history.is_none()
            && !args.check_asset_distribution
            && !args.asset_conflicts
            && !version_test
        {
            clock_sandbox::prepare(cfg, self.frozen, &self.listen, args.launcher_slot.is_some())?
        } else {
            anyhow::ensure!(
                !version_test || self.frozen.is_none(),
                "不能把测试时钟用于版本测试账号；请使用独立的空 log_dir"
            );
            None
        };
        // Refuse an incompatible instance before opening mutable config/account stores.
        // Asset-only checks and release preparation do not open the player store.
        if !args.check_asset_distribution && !version_test {
            if let Some(root) = cfg.log_dir.as_deref() {
                dtnext_store::validate_player_store_root(std::path::Path::new(root))
                    .context("玩家存档目录格式不兼容，请配置一个全新的 log_dir；旧数据未改动")?;
            }
        }

        Ok(lease)
    }
}
