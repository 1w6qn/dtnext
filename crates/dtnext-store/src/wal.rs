//! 分片持久化：结果日志（WAL）与启动恢复。
//!
//! 目录布局（每个分片一个子目录）：
//!
//!   <log_dir>/shard-<id>/
//!     wal-<first_seq>.log   结果日志（DTL3 帧，追加写）
//!
//! 一致性语义：
//! - 位于内存中的玩家，每个改变状态的操作先写 WAL（write-ahead），再改状态；
//! - 快照 seq=S 表示"包含所有 seq<S 的 WAL 记录对应的状态"；写完快照后删除被覆盖的
//!   WAL 文件，并从 seq=S 开新文件；
//! - 启动按帧校验 WAL，按 uid 保存 seq>=S 的记录位置；玩家首次访问时读取并重放自己的尾部记录；

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};

const LOG_MAGIC: &[u8; 8] = b"DTL3HDR1";
const WAL_HEADER_LEN: usize = 44;

/// 一条 WAL 记录。
#[derive(Debug, Clone)]
pub struct Record {
    pub seq: u64,
    pub ts: i64,
    pub uid: String,
    pub op: u16,
    pub payload: Vec<u8>,
}

pub struct PendingRecord {
    seq: u64,
    ts: i64,
    op: u16,
    payload: PendingPayload,
}

enum PendingPayload {
    Wal {
        path: Arc<PathBuf>,
        offset: u64,
        len: u32,
        crc: u32,
    },
    Owned(Vec<u8>),
}

impl PendingRecord {
    pub fn owned(seq: u64, ts: i64, op: u16, payload: Vec<u8>) -> Self {
        Self {
            seq,
            ts,
            op,
            payload: PendingPayload::Owned(payload),
        }
    }
}

/// 按玩家基线过滤，物化时只保有一条正文。
pub fn pending_records<'a>(
    uid: &'a str,
    records: &'a [PendingRecord],
    base: u64,
) -> impl Iterator<Item = Result<Record>> + 'a {
    let mut current_file: Option<(&'a Path, File, u64)> = None;
    records.iter().filter(move |record| record.seq >= base).map(move |record| {
        let payload = match &record.payload {
            PendingPayload::Owned(payload) => payload.clone(),
            PendingPayload::Wal { path, offset, len, crc } => {
                if current_file.as_ref().is_none_or(|(open, _, _)| *open != path.as_path()) {
                    let file = File::open(path.as_path())
                        .with_context(|| format!("open wal {}", path.display()))?;
                    let file_len = file.metadata()?.len();
                    current_file = Some((path.as_path(), file, file_len));
                }
                let (_, file, file_len) = current_file.as_mut().expect("WAL file opened");
                if *offset > *file_len || u64::from(*len) > *file_len - *offset {
                    bail!("truncated wal {} at seq {}", path.display(), record.seq);
                }
                let mut payload = vec![0; *len as usize];
                file.seek(SeekFrom::Start(*offset))
                    .and_then(|_| file.read_exact(&mut payload))
                    .with_context(|| format!("read wal {} seq {}", path.display(), record.seq))?;
                if crc32fast::hash(&payload) != *crc {
                    bail!("invalid CRC in wal {} seq {}", path.display(), record.seq);
                }
                payload
            }
        };
        Ok(Record {
            seq: record.seq,
            ts: record.ts,
            uid: uid.to_owned(),
            op: record.op,
            payload,
        })
    })
}

/// 编码正文时为 DTL3 的固定字段和变长 uid 留出空间。
pub fn frame_prefix_len(uid: &str) -> Result<usize> {
    ensure!(u16::try_from(uid.len()).is_ok(), "WAL uid exceeds frame length");
    Ok(WAL_HEADER_LEN + uid.len())
}

/// 固定头包含 UID 和正文各自的 CRC；先校验固定头，才能用两个长度判断是否为半帧。
fn fill_prefix(
    prefix: &mut [u8],
    seq: u64,
    ts: i64,
    uid: &str,
    op: u16,
    payload: &[u8],
) -> Result<()> {
    let len = u32::try_from(payload.len()).context("WAL payload exceeds frame length")?;
    let (header, uid_bytes) = prefix.split_at_mut(WAL_HEADER_LEN);
    header[..8].copy_from_slice(LOG_MAGIC);
    header[8..16].copy_from_slice(&seq.to_le_bytes());
    header[16..24].copy_from_slice(&ts.to_le_bytes());
    header[24..26].copy_from_slice(&op.to_le_bytes());
    header[26..28].copy_from_slice(&(uid.len() as u16).to_le_bytes());
    header[28..32].copy_from_slice(&len.to_le_bytes());
    header[32..36].copy_from_slice(&crc32fast::hash(uid.as_bytes()).to_le_bytes());
    header[36..40].copy_from_slice(&crc32fast::hash(payload).to_le_bytes());
    let header_crc = crc32fast::hash(&header[..40]);
    header[40..].copy_from_slice(&header_crc.to_le_bytes());
    uid_bytes.copy_from_slice(uid.as_bytes());
    Ok(())
}

struct WalScan {
    records: Vec<(String, PendingRecord)>,
    end_seq: u64,
    valid_bytes: u64,
    bytes: u64,
}

enum Scan<'a> {
    Validate(&'a dyn Fn(&Record) -> Result<()>),
    Index { base: u64 },
}

/// 打开数据库前顺序预检整帧，取得数据库检查点后重新核对文件并仅索引未覆盖部分。
fn scan_wal(path: &Path, start: u64, last_segment: bool, mode: Scan<'_>) -> Result<WalScan> {
    let file = File::open(path).with_context(|| format!("open wal {}", path.display()))?;
    let bytes = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let path = Arc::new(path.to_owned());
    let mut records = Vec::new();
    let mut end_seq = start;
    let mut offset = 0;
    let mut uid_bytes = Vec::new();
    let mut payload_chunk = [0; 64 * 1024];
    let mut payload = Vec::new();
    while offset < bytes {
        let mut header = [0; WAL_HEADER_LEN];
        let header_len = (bytes - offset).min(WAL_HEADER_LEN as u64) as usize;
        reader.read_exact(&mut header[..header_len])?;
        let magic_len = header_len.min(LOG_MAGIC.len());
        ensure!(
            header[..magic_len] == LOG_MAGIC[..magic_len],
            "invalid WAL magic at byte {offset}"
        );
        if header_len > LOG_MAGIC.len() {
            let seq_bytes = &header[8..header_len.min(16)];
            ensure!(
                seq_bytes == &end_seq.to_le_bytes()[..seq_bytes.len()],
                "expected WAL sequence {end_seq} at byte {offset}"
            );
        }
        if header_len < WAL_HEADER_LEN {
            break;
        }
        let seq = end_seq;
        let header_crc = u32::from_le_bytes(header[40..].try_into().unwrap());
        ensure!(
            crc32fast::hash(&header[..40]) == header_crc,
            "invalid WAL header CRC at sequence {seq}"
        );
        let ts = i64::from_le_bytes(header[16..24].try_into().unwrap());
        let op = u16::from_le_bytes(header[24..26].try_into().unwrap());
        let uid_len = u16::from_le_bytes(header[26..28].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(header[28..32].try_into().unwrap());
        let uid_crc = u32::from_le_bytes(header[32..36].try_into().unwrap());
        let crc = u32::from_le_bytes(header[36..40].try_into().unwrap());
        let metadata_bytes = (WAL_HEADER_LEN + uid_len) as u64;
        if metadata_bytes > bytes - offset {
            break;
        }
        uid_bytes.resize(uid_len, 0);
        reader.read_exact(&mut uid_bytes)?;
        ensure!(
            crc32fast::hash(&uid_bytes) == uid_crc,
            "invalid WAL uid CRC at sequence {seq}"
        );
        let uid = std::str::from_utf8(&uid_bytes).context("invalid WAL uid")?;
        let payload_offset = offset + metadata_bytes;
        if u64::from(len) > bytes - payload_offset {
            break;
        }
        let mut hasher = crc32fast::Hasher::new();
        payload.clear();
        let mut remaining = len as usize;
        while remaining > 0 {
            let chunk_len = remaining.min(payload_chunk.len());
            let chunk = &mut payload_chunk[..chunk_len];
            reader.read_exact(chunk)?;
            hasher.update(chunk);
            if matches!(mode, Scan::Validate(_)) {
                payload.try_reserve(chunk_len)?;
                payload.extend_from_slice(chunk);
            }
            remaining -= chunk_len;
        }
        ensure!(
            hasher.finalize() == crc,
            "invalid WAL CRC at sequence {seq}"
        );
        end_seq = seq.checked_add(1).context("WAL sequence overflow")?;
        if let Scan::Validate(validate) = mode {
            let record = Record { seq, ts, uid: uid.to_owned(), op, payload };
            validate(&record).with_context(|| format!("validate WAL sequence {seq}"))?;
            payload = record.payload;
        } else if matches!(mode, Scan::Index { base } if seq >= base) {
            let record = PendingRecord {
                seq,
                ts,
                op,
                payload: PendingPayload::Wal {
                    path: Arc::clone(&path),
                    offset: payload_offset,
                    len,
                    crc,
                },
            };
            records.push((uid.to_owned(), record));
        }
        offset = payload_offset + u64::from(len);
    }
    ensure!(offset == bytes || last_segment, "incomplete frame in sealed WAL at byte {offset}");
    Ok(WalScan {
        records,
        end_seq,
        valid_bytes: offset,
        bytes,
    })
}

/// 列出目录下所有 WAL 文件，按起始序号升序。
fn list_wal_files(dir: &Path) -> Result<Vec<(u64, PathBuf)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err).with_context(|| format!("list log dir {}", dir.display())),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let lower = name.to_ascii_lowercase();
        let Some(raw) = lower.strip_prefix("wal-").and_then(|s| s.strip_suffix(".log")) else {
            continue;
        };
        // 不能把损坏的段名当成没有日志，也不能把同一序号的别名当成新写段。
        let start = raw.parse::<u64>().with_context(|| format!("invalid WAL segment name {name}"))?;
        ensure!(
            name == format!("wal-{start}.log") && entry.file_type()?.is_file(),
            "invalid WAL segment {}",
            entry.path().display()
        );
        files.push((start, entry.path()));
    }
    files.sort_by_key(|(start, _)| *start);
    Ok(files)
}

/// Read-only vnext preflight. Reject every old segment, even if a checkpoint
/// would otherwise cover it; never truncate or remove an unsupported generation.
pub fn validate_directory_format(dir: &Path) -> Result<()> {
    for (_, path) in list_wal_files(dir)? {
        let mut file = File::open(&path)?;
        let mut magic = [0; LOG_MAGIC.len()];
        let len = file.metadata()?.len().min(LOG_MAGIC.len() as u64) as usize;
        file.read_exact(&mut magic[..len])?;
        ensure!(magic[..len] == LOG_MAGIC[..len], "unsupported WAL generation in {}", path.display());
    }
    Ok(())
}
/// Validate semantic payloads without opening a writer or repairing a tail.
/// This also checks covered records, so unsupported generations cannot be
/// silently discarded simply because a checkpoint happens to cover them.
pub fn validate_directory_records(dir: &Path, validate: impl Fn(&Record) -> Result<()>) -> Result<()> {
    let mut files = list_wal_files(dir)?.into_iter().peekable();
    while let Some((first, path)) = files.next() {
        scan_wal(&path, first, files.peek().is_none(), Scan::Validate(&validate))
            .with_context(|| format!("validate WAL {}", path.display()))?;
    }
    Ok(())
}
/// 单条记录写入后的持久化级别。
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
            self.path.display(), self.seq, self.rollback_error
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
    let info = FILE_ALLOCATION_INFO { AllocationSize: i64::try_from(end).ok()? };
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
        return Err(std::io::Error::other("unexpected WAL length during rollback"));
    }
    if end > valid_bytes {
        file.set_len(valid_bytes)?;
    }
    file.sync_all()
}

/// WAL 追加器（单文件、单线程）。
pub struct WalWriter {
    path: PathBuf,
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
        ensure!(!existing || file.metadata()?.len() == 0, "nonempty WAL at {}", path.display());
        Ok(Self {
            path,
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
        if path != self.path {
            // 增量快照的 cutoff 可能早于段尾。轮换前必须确认尾部也已落盘。
            self.sync_pending()?;
            let mut next = Self::open(path, self.seq, false)?;
            next.previous = std::mem::take(&mut self.previous);
            next.previous.push((self.seq, self.path.clone()));
            self.take_file();
            *self = next;
        }
        self.discard_covered(covered);
        Ok(())
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// 调用方已在正文前预留 frame_prefix_len(uid) 字节。只在追加成功后返回正文。
    pub fn append_frame<'a>(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        frame: &'a mut [u8],
        durability: AppendDurability,
    ) -> Result<&'a [u8]> {
        let frame_start = Instant::now();
        let next_seq = self.seq.checked_add(1).context("WAL sequence overflow")?;
        let attempted_end = self.valid_bytes.checked_add(frame.len() as u64)
            .context("WAL size overflow")?;
        let offset = frame_prefix_len(uid)?;
        let (prefix, payload) = frame.split_at_mut_checked(offset)
            .context("missing WAL frame prefix")?;
        fill_prefix(prefix, self.seq, ts, uid, op, payload)?;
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
                    path: self.path.clone(),
                    seq: self.seq,
                    rollback_error,
                };
                tracing::error!(error = %error, outcome = %unknown, "WAL recovery required");
                return Err(error).context(unknown);
            }
            return Err(error).with_context(|| {
                format!("WAL append rolled back at {} sequence {}", self.path.display(), self.seq)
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
        self.seq = next_seq;
        self.valid_bytes = attempted_end;
        if durability == AppendDurability::Sync {
            self.synced_seq = next_seq;
        }
        Ok(&frame[offset..])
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
        self.file.as_ref().context("wal writer is closed")?.sync_all()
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

/// 启动时从状态库检查点恢复的 WAL 尾部。
pub struct Recovery {
    pub pending: HashMap<String, Vec<PendingRecord>>,
    pub wal: WalWriter,
    pub next_seq: u64,
}

/// 只读扫描结果。分片层持有对应数据库的独占权，全部分片就绪后才激活写入。
pub struct RecoveryPlan {
    dir: PathBuf,
    checkpoint: u64,
    next_seq: u64,
    pending: HashMap<String, Vec<PendingRecord>>,
    segments: Vec<(u64, PathBuf)>,
    incomplete_tail: Option<(PathBuf, u64)>,
}

impl RecoveryPlan {
    pub fn scan(dir: &Path, checkpoint: u64, max_player_seq: u64) -> Result<Self> {
        let mut files = list_wal_files(dir)?.into_iter().peekable();
        let mut plan = Self {
            dir: dir.to_owned(),
            checkpoint,
            next_seq: checkpoint,
            pending: HashMap::new(),
            segments: Vec::new(),
            incomplete_tail: None,
        };
        while let Some((start, path)) = files.next() {
            let next_start = files.peek().map(|(start, _)| *start);
            ensure!(
                next_start != Some(start),
                "duplicate WAL segment starting at {start}"
            );
            ensure!(
                start < checkpoint || start == plan.next_seq,
                "expected WAL segment at {}, found {}",
                plan.next_seq,
                path.display()
            );
            let scan = scan_wal(&path, start, next_start.is_none(), Scan::Index { base: checkpoint })
                .with_context(|| format!("scan WAL {}", path.display()))?;
            if let Some((_, first)) = scan.records.first() {
                ensure!(
                    first.seq == plan.next_seq,
                    "expected WAL sequence {}, found {} in {}",
                    plan.next_seq,
                    first.seq,
                    path.display()
                );
            }
            plan.next_seq = plan.next_seq.max(scan.end_seq);
            for (uid, record) in scan.records {
                plan.pending.entry(uid).or_default().push(record);
            }
            if scan.valid_bytes < scan.bytes {
                plan.incomplete_tail = Some((path.clone(), scan.valid_bytes));
            }
            plan.segments.push((scan.end_seq, path));
        }
        // 逐出与增量快照允许玩家领先于检查点，但不能超过完整日志末尾，否则续写会复用序号。
        ensure!(
            plan.next_seq >= max_player_seq,
            "WAL next sequence {} behind player baseline {max_player_seq} (checkpoint {checkpoint}) at {}; restore a consistent backup",
            plan.next_seq, dir.display()
        );
        Ok(plan)
    }

    pub fn pending_uids(&self) -> impl Iterator<Item = &String> {
        self.pending.keys()
    }

    pub fn activate(self) -> Result<Recovery> {
        let checkpoint = self.checkpoint;
        if let Some((ref path, valid)) = self.incomplete_tail {
            let file = OpenOptions::new().write(true).open(path)?;
            file.set_len(valid)
                .and_then(|_| file.sync_all())
                .with_context(|| format!("trim incomplete WAL {}", path.display()))?;
        }
        // 上次进程可能在 Flush 后直接退出。新写段不能替旧段同步未被检查点覆盖的尾部。
        for (end, path) in &self.segments {
            if *end > checkpoint && !self.incomplete_tail.as_ref().is_some_and(|(p, _)| p == path) {
                OpenOptions::new().write(true).open(path)
                    .and_then(|file| file.sync_all())
                    .with_context(|| format!("sync recovered WAL {}", path.display()))?;
            }
        }
        let path = self.dir.join(format!("wal-{}.log", self.next_seq));
        let existing = self.segments.iter().any(|(_, seen)| seen == &path);
        let mut wal = WalWriter::open(path, self.next_seq, existing)?;
        wal.previous = self
            .segments
            .into_iter()
            .filter(|(_, path)| path != &wal.path)
            .collect();
        wal.discard_covered(checkpoint);
        Ok(Recovery {
            pending: self.pending,
            wal,
            next_seq: self.next_seq,
        })
    }
}
