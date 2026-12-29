//! Desktop-hosted local servers own the slot lock themselves. Dropping a window
//! does not signal shutdown. Only an explicit request inside this unique run
//! directory can take the same graceful, durable shutdown path as Ctrl+C.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) struct Host {
    _lease: File,
    run: PathBuf,
    identity: Vec<u8>,
}

impl Host {
    pub(crate) fn start(slot: &str, config: &Path, release: &str) -> Result<Self> {
        ensure!(matches!(slot, "normal" | "maxed")
            || slot.strip_prefix("slot-").is_some_and(|id| {
                id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
            }), "invalid desktop slot");
        ensure!(release.len() == 64 && release.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid desktop release fingerprint");
        let work = std::env::current_dir()?.canonicalize()?;
        let ui = work.ancestors().nth(3).context("missing desktop workspace")?;
        ensure!(work == ui.join("service/shared").join(slot), "desktop slot/work mismatch");
        let cfg = config.canonicalize()?;
        let run = cfg.parent().context("missing desktop run folder")?.to_owned();
        let run_id = run.file_name().and_then(|n| n.to_str()).context("invalid desktop run")?;
        ensure!(cfg == run.join("server.toml") && run.parent() == Some(ui.join("reports").as_path())
            && run_id.strip_prefix("service-").and_then(|s| s.split_once('-')).is_some_and(|(ns, pid)|
                ns.parse::<u128>().is_ok() && pid.parse::<u32>().is_ok()), "unrecognized desktop config");
        let lock_path = work.join("host.lock");
        if lock_path.try_exists()? {
            ensure!(lock_path.canonicalize()? == lock_path && lock_path.is_file(), "invalid host lease");
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0);
        }
        let lease = opts.open(lock_path).context("slot already hosted")?;
        lease.try_lock().context("slot lease in use")?;
        let record = serde_json::json!({
            "schema": 1, "pid": std::process::id(), "slot": slot, "release": release, "run": run_id,
        });
        let identity = serde_json::to_vec(&record)?;
        ensure!(!run.join("stop.request").try_exists()?, "stale shutdown request");
        let host = Self { _lease: lease, run, identity };
        host.record("host.json")?;
        Ok(host)
    }

    pub(crate) fn record(&self, name: &str) -> Result<()> {
        let mut output = File::create_new(self.run.join(name))?;
        output.write_all(&self.identity)?;
        output.sync_all()?;
        Ok(())
    }

    pub(crate) async fn stop_request(host: Option<&Host>) {
        let Some(host) = host else { return std::future::pending().await; };
        let path = host.run.join("stop.request");
        loop {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if fs::symlink_metadata(&path).is_ok_and(|meta| {
                meta.is_file() && meta.len() == host.identity.len() as u64
            }) && fs::read(&path).is_ok_and(|bytes| bytes == host.identity) {
                return;
            }
        }
    }
}
