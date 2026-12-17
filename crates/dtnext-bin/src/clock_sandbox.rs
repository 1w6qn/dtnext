//! An explicit frozen clock must never share the real player, config, order or social stores.
use anyhow::{ensure, Context, Result};
use dtnext_config::Config;
use std::{fs::{self, File, OpenOptions}, io::Write, net::SocketAddr, path::Path};

const LAB: &str = ".dtnext-clock-lab";
const SIGNATURE: &[u8] = b"DTNext isolated business clock v1\n";

fn regular(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(!meta.file_type().is_symlink(), "隔离时钟目录不允许符号链接");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(meta.file_attributes() & 0x400 == 0, "隔离时钟目录不允许重解析点");
    }
    Ok(())
}

fn loopback(s: &str) -> bool {
    s.parse::<SocketAddr>().is_ok_and(|addr| addr.ip().is_loopback())
}

/// Retain the lease until all runtime tasks exit. Fail closed before opening any mutable store.
pub(super) fn prepare(
    cfg: &mut Config, clock: Option<i64>, listen: &str, desktop_slot: bool,
) -> Result<Option<File>> {
    let Some(root) = cfg.log_dir.as_deref().map(Path::new) else {
        ensure!(clock.is_none(), "测试时钟需要独立的空 log_dir，不能使用默认数据目录");
        return Ok(None);
    };
    let lab = root.join(LAB);
    let Some(now) = clock else {
        ensure!(!lab.try_exists()? && !root.join("clock.identity").try_exists()?
            && !root.parent().is_some_and(|p| p.ends_with(LAB)),
            "这是隔离时钟测试目录。请切回普通存档目录，不能混用时钟。");
        return Ok(None);
    };
    ensure!(!desktop_slot && now > 0 && now <= 253_402_300_799,
        "不允许给日常启动槽使用测试时钟，或时钟值无效");
    ensure!(cfg.user_accounts.is_none() && cfg.external_pay.is_none()
        && !cfg.auth_mode.eq_ignore_ascii_case("managed"),
        "测试时钟不能连接正式账号或支付服务");
    ensure!(loopback(listen) && [
        &cfg.arkhub_listen, &cfg.autochess_listen, &cfg.enemy_duel_listen,
        &cfg.multiplay_listen, &cfg.multiplay_v3_listen, &cfg.admin_listen, &cfg.manage.listen,
    ].into_iter().flatten().all(|addr| loopback(addr)),
        "测试时钟仅允许独立本机回环实例，不能监听外部地址");
    ensure!(std::env::var_os("DTNEXT_LOG_FILE").is_none(),
        "测试时钟不能共用 DTNEXT_LOG_FILE，请在独立进程中移除该变量");
    ensure!(!root.as_os_str().is_empty(), "测试时钟必须指定全新空目录");
    fs::create_dir_all(root)?;
    regular(root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        // The benchmark launcher redirects its own stdout/stderr before startup.
        ensure!((name == LAB && entry.file_type()?.is_dir())
            || ((name == "server.out" || name == "server.err") && entry.file_type()?.is_file()),
            "拒绝在已有存档或非空 log_dir 上使用测试时钟；请另选一个空测试目录。原档未打开。");
    }
    let marker = lab.join("clock.identity");
    if !lab.try_exists()? {
        fs::create_dir(&lab).context("初始化隔离时钟目录")?;
        let mut first = OpenOptions::new().write(true).create_new(true).open(&marker)?;
        first.write_all(SIGNATURE)?;
        first.sync_all()?;
    }
    regular(&lab)?;
    regular(&marker)?;
    ensure!(fs::metadata(&marker)?.len() == SIGNATURE.len() as u64
        && fs::read(&marker)? == SIGNATURE, "隔离时钟目录标识不完整，请另选空目录");
    let lease = OpenOptions::new().read(true).write(true).open(&marker)?;
    lease.try_lock().context("隔离时钟实例正在运行，不能重复打开")?;
    for entry in fs::read_dir(&lab)? {
        regular(&entry?.path())?;
    }
    let lab = fs::canonicalize(lab)?;
    let path = |name| lab.join(name).to_string_lossy().into_owned();
    cfg.log_dir = Some(path("players"));
    cfg.config_path = Some(path("config.redb"));
    cfg.social_path = Some(path("social.redb"));
    cfg.pay_orders_path = Some(path("orders.json"));
    cfg.mail_path = Some(path("mails.json"));
    // Never open a normal management token or launch a content updater from an isolated test.
    cfg.manage.token_file = Some(path("admin-token"));
    cfg.manage.lua_console_write = false;
    cfg.client_lua_console = false;
    cfg.arkhub_pixel_review_token_env = None;
    if let Some(update) = cfg.resource_update.as_mut() {
        update.on_start = false;
    }
    if cfg.log.file.is_some() { cfg.log.file = Some(lab.join("server.log")); }
    cfg.storage.require_shard_storage_on_start = true;
    eprintln!("测试时钟 {now} · 数据已隔离至 {}，不使用普通存档。", lab.display());
    Ok(Some(lease))
}
