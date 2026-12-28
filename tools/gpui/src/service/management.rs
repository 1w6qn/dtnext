use super::Service;
use crate::{backend, native::os};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    process::ChildStdin,
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};

const RECEIPT_LIMIT: u64 = 2048;

#[derive(Debug)]
pub(super) struct Management {
    work: PathBuf,
    // 临时导入服务依靠父进程的标准输入存活，最后一个桌面句柄释放时关闭。
    _import_parent: Option<ChildStdin>,
}

impl Management {
    pub(super) fn new(work: PathBuf, parent: Option<ChildStdin>) -> Arc<Self> {
        Arc::new(Self {
            work,
            _import_parent: parent,
        })
    }
}

#[derive(Deserialize)]
struct Identity {
    schema: u32,
    pid: u32,
    slot: String,
    release: String,
    run: String,
}

pub(super) struct Receipt<'a> {
    dir: &'a Path,
    bytes: Vec<u8>,
}

impl Service {
    pub fn managed(&self) -> bool {
        self.management.is_some()
    }

    pub(crate) fn managed_work(&self) -> Result<&Path> {
        self.checked_work("非托管服务需要输入管理令牌")
    }

    pub(super) fn checked_work(&self, message: &'static str) -> Result<&Path> {
        let host = self.management.as_ref().context(message)?;
        self.receipt()?;
        Ok(&host.work)
    }

    pub(super) fn receipt(&self) -> Result<Receipt<'_>> {
        let dir = self.log.parent().context("没有桌面托管记录")?;
        let marker = dir.join("host.json");
        ensure!(os::plain(&marker), "托管凭据位置已变化");
        let bytes = backend::read_limit(&marker, RECEIPT_LIMIT)?;
        let record: Identity = dtnext_json::from_slice(&bytes)?;
        ensure!(
            record.schema == 1
                && record.pid == self.pid
                && record.slot == self.slot
                && record.release == self.release
                && dir.file_name().and_then(|s| s.to_str()) == Some(record.run.as_str())
                && !dir.join("stop.request").try_exists()?
                && !dir.join("stopped.json").try_exists()?,
            "实例已变化或正在停服，请刷新"
        );
        Ok(Receipt { dir, bytes })
    }

    pub fn stop(&self) -> Result<()> {
        let host = self
            .management
            .as_ref()
            .context("仅能停止本机桌面托管的服务")?;
        let Receipt {
            dir: run,
            bytes: receipt,
        } = self.receipt()?;
        // 服务端逐字节核对身份，写完分片快照后才出具同一份回执。
        let mut request = tempfile::NamedTempFile::new_in(run)?;
        request.write_all(&receipt)?;
        request.as_file().sync_all()?;
        request
            .persist_noclobber(run.join("stop.request"))
            .map_err(|err| err.error)?;
        let started = Instant::now();
        loop {
            if File::open(host.work.join("host.lock")).is_ok() {
                ensure!(
                    backend::read_limit(&run.join("stopped.json"), RECEIPT_LIMIT)
                        .is_ok_and(|data| data == receipt),
                    "未收到正常停服回执，请检查服务日志"
                );
                return Ok(());
            }
            ensure!(
                started.elapsed() < Duration::from_secs(60),
                "停服请求已发送，等待保存回执超时"
            );
            sleep(Duration::from_millis(200));
        }
    }
}
