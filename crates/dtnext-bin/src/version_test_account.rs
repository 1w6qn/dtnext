//! 版本测试服的状态隔离和启动期创建。

use std::path::Path;

use anyhow::{ensure, Context, Result};
use dtnext_config::Config;
use dtnext_data::resources::Release;
use dtnext_shard::{ControlRequest, ShardRouter};

pub fn configure(cfg: &mut Config, root: &Path, release: &Release) -> Result<()> {
    ensure!(
        !root.as_os_str().is_empty() && root.is_absolute(),
        "version_test_account_dir 必须是测试专用绝对路径"
    );
    ensure!(
        cfg.external_pay.is_none() && !cfg.shop_free_cash_purchase,
        "版本测试账号模式不同时启用支付配置"
    );
    let dir = if cfg.version_test_account_shared {
        root.to_owned()
    } else {
        root.join(&release.id)
    };
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("create test directory {}", dir.display()))?;
    let under = |path| dir.join(path).to_string_lossy().into_owned();
    cfg.log_dir = Some(under("players"));
    cfg.config_path = Some(under("config.redb"));
    cfg.social_path = Some(under("social.redb"));
    cfg.mail_path = Some(under("mails.json"));
    cfg.pay_orders_path = Some(under("orders.json"));
    cfg.mail_seed_file = None;
    cfg.storage.require_shard_storage_on_start = true;
    // Each release directory uses a stable layout even when host CPU count changes.
    cfg.shards = 1;
    Ok(())
}

pub async fn claim_earned_record_restoration(router: &ShardRouter, uid: &str, now: i64) -> Result<usize> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.control_router().handle_for(uid)
        .try_send(ControlRequest::ClaimEarnedRecordRestoration { uid: uid.to_owned(), now, reply: tx })
        .map_err(anyhow::Error::msg)?;
    rx.await.context("记录修复补领未收到分片回执")?
}

pub async fn prepare(
    router: &ShardRouter, uid: &str, template: dtnext_rules::SaveTemplate, now: i64,
) -> Result<bool> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    router
        .control_router()
        .handle_for(uid)
        .try_send(ControlRequest::PreparePlayerTemplate {
            uid: uid.to_owned(),
            template,
            now,
            reply: tx,
        })
        .map_err(anyhow::Error::msg)?;
    rx.await.context("测试账号准备未收到分片回执")?
}
