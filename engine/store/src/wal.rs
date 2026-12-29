//! 分片快照水位是下一条待应用的序号。玩家可单独提前落库，恢复时还须核对各自的基线。

mod frame;
mod record;
mod recovery;

use frame::Header;
pub use frame::frame_prefix_len;
pub use record::{visit_pending, PendingRecord, Record};
pub use recovery::{validate_directory_format, validate_directory_records, Recovery, RecoveryPlan};

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppendDurability {
    Flush,
    Sync,
}

/// 追加失败且无法确认回滚已落盘。恢复可能重放该帧，调用方不能假定写入未生效。
#[derive(Debug)]
pub struct CommitOutcomeUnknown {
    path: PathBuf,
    seq: u64,
    rollback_error: std::io::Error,
}

impl std::fmt::Display for CommitOutcomeUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "WAL commit outcome unknown at {} sequence {}: rollback failed: {}",
            self.path.display(),
            self.seq,
            self.rollback_error
        )
    }
}

impl std::error::Error for CommitOutcomeUnknown {}

#[cfg(windows)]
fn resize_handle(file: &File) -> std::io::Result<File> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        ReOpenFile, FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    // SAFETY: 从有效的追加句柄另取同一文件的大小调整权限，不按路径重新打开。
    let raw = unsafe {
        ReOpenFile(
            file.as_raw_handle(),
            FILE_GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            0,
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: ReOpenFile 成功返回独立句柄，所有权转交给 File。
    Ok(unsafe { File::from_raw_handle(raw) })
}

/// 仅增加物理分配量，不能用 set_len 在有效帧后留下零填充。
#[cfg(windows)]
fn reserve_wal_space(file: &File, allocation: &mut Option<File>, bytes: u64) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAllocationInfo, SetFileInformationByHandle, FILE_ALLOCATION_INFO,
    };

    let ahead = bytes.checked_add(4 * 1024 * 1024)?;
    let end = file.metadata().ok()?.len().checked_add(ahead)?;
    let info = FILE_ALLOCATION_INFO {
        AllocationSize: i64::try_from(end).ok()?,
    };
    if allocation.is_none() {
        *allocation = resize_handle(file).ok();
    }
    let handle = allocation.as_ref()?.as_raw_handle();
    // SAFETY: 句柄及匹配 FileAllocationInfo 的结构体在同步调用期间都有效。
    let ok = unsafe {
        SetFileInformationByHandle(
            handle,
            FileAllocationInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    (ok != 0).then_some(ahead)
}

fn rollback_append(file: &File, valid_bytes: u64, attempted_end: u64) -> std::io::Result<()> {
    // Windows 的追加句柄缺少 FILE_WRITE_DATA，截断和同步均使用另取的同一文件句柄。
    #[cfg(windows)]
    let file = resize_handle(file)?;
    let end = file.metadata()?.len();
    if !(valid_bytes..=attempted_end).contains(&end) {
        return Err(std::io::Error::other(
            "unexpected WAL length during rollback",
        ));
    }
    if end > valid_bytes {
        file.set_len(valid_bytes)?;
    }
    file.sync_all()
}

pub struct WalWriter {
    path: Arc<PathBuf>,
    file: Option<File>,
    seq: u64,
    synced_seq: u64,
    valid_bytes: u64,
    #[cfg(windows)]
    reserve_after: u64,
    #[cfg(windows)]
    allocation: Option<File>,
    // 已扫描过的封闭段及其排他结束序号。快照只回收这些段。
    previous: Vec<(u64, PathBuf)>,
}

impl WalWriter {
    fn open(path: PathBuf, start_seq: u64, existing: bool) -> Result<Self> {
        let file = OpenOptions::new()
            .create_new(!existing)
            .append(true)
            .open(&path)
            .with_context(|| format!("open wal {}", path.display()))?;
        // 续用同序号的段只可能是空段（含恢复时已裁剪的首帧）。
        ensure!(
            !existing || file.metadata()?.len() == 0,
            "nonempty WAL at {}",
            path.display()
        );
        Ok(Self {
            path: Arc::new(path),
            file: Some(file),
            seq: start_seq,
            synced_seq: start_seq,
            valid_bytes: 0,
            // 小段按需写入，避免每个空闲分片都占用一块磁盘空间。
            #[cfg(windows)]
            reserve_after: 1024 * 1024,
            #[cfg(windows)]
            allocation: None,
            previous: Vec::new(),
        })
    }

    // Unix 上同步文件不会保证其目录项落盘。新段可写之前必须能按段名恢复。
    #[cfg(unix)]
    fn sync_segment_entry(&mut self) -> Result<()> {
        let parent = self.path.parent().filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."));
        if let Err(error) = File::open(parent).and_then(|dir| dir.sync_all()) {
            self.take_file();
            return Err(error).with_context(|| format!("sync WAL directory for {}", self.path.display()));
        }
        Ok(())
    }

    fn discard_covered(&mut self, checkpoint: u64) {
        self.previous.retain(|(end, path)| {
            if *end > checkpoint {
                return true;
            }
            match fs::remove_file(path) {
                Ok(()) => false,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "remove covered wal file failed");
                    true
                }
            }
        });
    }

    /// 轮换当前写段，但只回收已 durable 的检查点之前的封闭段。
    pub fn checkpoint(&mut self, covered: u64) -> Result<()> {
        ensure!(self.file.is_some(), "wal writer is closed");
        let path = self.path.with_file_name(format!("wal-{}.log", self.seq));
        if path != *self.path {
            // 增量快照的 cutoff 可能早于段尾。轮换前必须确认尾部也已落盘。
            self.sync_pending()?;
            let mut next = Self::open(path, self.seq, false)?;
            next.previous = std::mem::take(&mut self.previous);
            next.previous.push((self.seq, self.path.as_ref().clone()));
            self.take_file();
            *self = next;
            #[cfg(unix)]
            self.sync_segment_entry()?;
        }
        self.discard_covered(covered);
        Ok(())
    }

    pub fn segment_bytes(&self) -> Result<u64> {
        let mut bytes = self.path.metadata()?.len();
        for (_, path) in &self.previous {
            bytes += path.metadata()?.len();
        }
        Ok(bytes)
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn is_open(&self) -> bool {
        self.file.is_some()
    }

    /// 返回已提交的正文位置。未驻留的玩家按这个位置延迟物化，段回收受快照水位约束。
    pub fn append_frame(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        frame: &mut [u8],
        durability: AppendDurability,
    ) -> Result<PendingRecord> {
        let frame_start = Instant::now();
        let next_seq = self.seq.checked_add(1).context("WAL sequence overflow")?;
        let attempted_end = self
            .valid_bytes
            .checked_add(frame.len() as u64)
            .context("WAL size overflow")?;
        let header = Header::encode(frame, uid, self.seq, ts, op)?;
        let file = self.file.as_mut().context("wal writer is closed")?;
        let reserve_start = Instant::now();
        #[cfg(not(windows))]
        let write_start = reserve_start;
        #[cfg(windows)]
        let write_start = {
            let bytes = frame.len() as u64;
            if let Some(remaining) = self.reserve_after.checked_sub(bytes) {
                self.reserve_after = remaining;
                reserve_start
            } else {
                // 预留失败时本段退回普通追加，仍由下方的写入和耐久操作决定是否提交。
                self.reserve_after = reserve_wal_space(file, &mut self.allocation, bytes)
                    .map_or(u64::MAX, |ahead| ahead - bytes);
                Instant::now()
            }
        };
        let wrote = file.write_all(frame);
        let flush_start = Instant::now();
        let result = wrote.and_then(|_| {
            if durability == AppendDurability::Sync {
                file.sync_all()
            } else {
                file.flush()
            }
        });
        if let Err(error) = result {
            // 不走 close/Drop 的再次同步。即使回滚成功，故障写端也必须保持关闭。
            let file = self.take_file().expect("WAL writer was open");
            if let Err(rollback_error) = rollback_append(&file, self.valid_bytes, attempted_end) {
                let unknown = CommitOutcomeUnknown {
                    path: self.path.as_ref().clone(),
                    seq: self.seq,
                    rollback_error,
                };
                tracing::error!(error = %error, outcome = %unknown, "WAL recovery required");
                return Err(error).context(unknown);
            }
            return Err(error).with_context(|| {
                format!(
                    "WAL append rolled back at {} sequence {}",
                    self.path.display(),
                    self.seq
                )
            });
        }
        let finish = Instant::now();
        if finish.duration_since(frame_start) >= Duration::from_millis(100) {
            tracing::warn!(
                wal = %self.path.display(),
                seq = self.seq,
                bytes = frame.len(),
                sync = durability == AppendDurability::Sync,
                frame_us = (reserve_start - frame_start).as_micros() as u64,
                reserve_us = (write_start - reserve_start).as_micros() as u64,
                write_us = (flush_start - write_start).as_micros() as u64,
                durability_us = (finish - flush_start).as_micros() as u64,
                "slow WAL append"
            );
        }
        let record = PendingRecord::new(&self.path, self.valid_bytes, self.seq, header);
        self.seq = next_seq;
        self.valid_bytes = attempted_end;
        if durability == AppendDurability::Sync {
            self.synced_seq = next_seq;
        }
        Ok(record)
    }

    /// 先确保持久化游标不会超过可恢复的日志尾；同一批玩家共享一次同步。
    pub fn sync_pending(&mut self) -> Result<()> {
        ensure!(self.file.is_some(), "wal writer is closed");
        if self.synced_seq != self.seq {
            if let Err(error) = self.sync() {
                // 已发布的 Flush 记录不能撤回。保留原文件交给恢复，停止追加和检查点推进。
                self.take_file();
                return Err(error);
            }
            self.synced_seq = self.seq;
        }
        Ok(())
    }

    fn sync(&self) -> Result<()> {
        self.file
            .as_ref()
            .context("wal writer is closed")?
            .sync_all()
            .with_context(|| format!("sync WAL {}", self.path.display()))
    }

    fn take_file(&mut self) -> Option<File> {
        #[cfg(windows)]
        self.allocation.take();
        self.file.take()
    }

    pub fn close(&mut self) -> Result<()> {
        let result = self.sync();
        self.take_file();
        result
    }
}

impl Drop for WalWriter {
    fn drop(&mut self) {
        if self.file.is_some() {
            if let Err(error) = self.close() {
                tracing::error!(error = %error, "WAL sync failed on drop");
            }
        }
    }
}
