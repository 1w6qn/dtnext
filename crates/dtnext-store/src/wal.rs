//! 分片持久化：命令日志（WAL）与启动恢复。
//!
//! 目录布局（每个分片一个子目录）：
//!
//!   <log_dir>/shard-<id>/
//!     wal-<first_seq>.log   命令日志（DTL2 帧，追加写）
//!
//! 一致性语义：
//! - 位于内存中的玩家，每个改变状态的操作先写 WAL（write-ahead），再改状态；
//! - 快照 seq=S 表示"包含所有 seq<S 的 WAL 记录对应的状态"；写完快照后删除被覆盖的
//!   WAL 文件，并从 seq=S 开新文件；
//! - 启动按帧校验 WAL，按 uid 保存 seq>=S 的记录位置；玩家首次访问时读取并重放自己的尾部记录；

use std::collections::{hash_map::Entry, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
const LOG_MAGIC: &[u8; 4] = b"DTL2";

const WAL_HEADER_LEN: usize = 4 + 8 + 8 + 2;
const WAL_TAIL_LEN: usize = 2 + 4 + 4;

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

/// 先读取并验证整个 UID 的尾部，防止读错时留下部分重放的副作用。
pub fn load_pending(uid: &str, records: &[PendingRecord], base: u64) -> Result<Vec<Record>> {
    let mut files: HashMap<&Path, (File, u64)> = HashMap::new();
    let mut loaded = Vec::new();
    for record in records.iter().filter(|record| record.seq >= base) {
        let payload = match &record.payload {
            PendingPayload::Owned(payload) => payload.clone(),
            PendingPayload::Wal {
                path,
                offset,
                len,
                crc,
            } => {
                let (file, file_len) = match files.entry(path.as_path()) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let file = File::open(path.as_path())
                            .with_context(|| format!("open wal {}", path.display()))?;
                        let file_len = file.metadata()?.len();
                        entry.insert((file, file_len))
                    }
                };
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
        loaded.push(Record {
            seq: record.seq,
            ts: record.ts,
            uid: uid.to_owned(),
            op: record.op,
            payload,
        });
    }
    Ok(loaded)
}

/// 把一条记录编码成 DTL2 帧：magic|seq u64|ts i64|uid_len u16|uid|op u16|payload_len u32|crc u32|payload。
fn encode_frame(seq: u64, ts: i64, uid: &str, op: u16, payload: &[u8]) -> Vec<u8> {
    let uid_bytes = uid.as_bytes();
    let mut frame =
        Vec::with_capacity(WAL_HEADER_LEN + uid_bytes.len() + WAL_TAIL_LEN + payload.len());
    frame.extend_from_slice(LOG_MAGIC);
    frame.extend_from_slice(&seq.to_le_bytes());
    frame.extend_from_slice(&(ts as u64).to_le_bytes());
    frame.extend_from_slice(&(uid_bytes.len() as u16).to_le_bytes());
    frame.extend_from_slice(uid_bytes);
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

struct WalScan {
    records: Vec<(String, PendingRecord)>,
    max_seq: Option<u64>,
    valid_bytes: u64,
    bytes: u64,
}

fn read_wal_bytes(reader: &mut impl Read, out: &mut [u8]) -> io::Result<bool> {
    match reader.read_exact(out) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(err) => Err(err),
    }
}

/// 遇到撕裂或坏帧即停止；覆盖范围内的 payload 也校验，但不保存位置。
fn scan_wal(path: &Path, base: u64) -> Result<WalScan> {
    let file = File::open(path).with_context(|| format!("open wal {}", path.display()))?;
    let bytes = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let path = Arc::new(path.to_owned());
    let mut records = Vec::new();
    let mut max_seq = None::<u64>;
    let mut offset = 0;
    let mut uid_bytes = Vec::new();
    let mut payload_chunk = [0; 64 * 1024];
    'frames: while bytes - offset >= WAL_HEADER_LEN as u64 {
        let mut header = [0; WAL_HEADER_LEN];
        if !read_wal_bytes(&mut reader, &mut header)? || &header[..4] != LOG_MAGIC {
            break;
        }
        let seq = u64::from_le_bytes(header[4..12].try_into().unwrap());
        let ts = i64::from_le_bytes(header[12..20].try_into().unwrap());
        let uid_len = u16::from_le_bytes(header[20..22].try_into().unwrap()) as usize;
        let metadata_bytes = (WAL_HEADER_LEN + uid_len + WAL_TAIL_LEN) as u64;
        if metadata_bytes > bytes - offset {
            break;
        }
        uid_bytes.resize(uid_len, 0);
        let mut tail = [0; WAL_TAIL_LEN];
        if !read_wal_bytes(&mut reader, &mut uid_bytes)? || !read_wal_bytes(&mut reader, &mut tail)?
        {
            break;
        }
        let uid = match std::str::from_utf8(&uid_bytes) {
            Ok(uid) => uid,
            Err(_) => break,
        };
        let op = u16::from_le_bytes(tail[..2].try_into().unwrap());
        let len = u32::from_le_bytes(tail[2..6].try_into().unwrap());
        let crc = u32::from_le_bytes(tail[6..10].try_into().unwrap());
        let payload_offset = offset + metadata_bytes;
        if u64::from(len) > bytes - payload_offset {
            break;
        }
        let mut hasher = crc32fast::Hasher::new();
        let mut remaining = len as usize;
        while remaining > 0 {
            let chunk_len = remaining.min(payload_chunk.len());
            let chunk = &mut payload_chunk[..chunk_len];
            if !read_wal_bytes(&mut reader, chunk)? {
                break 'frames;
            }
            hasher.update(chunk);
            remaining -= chunk_len;
        }
        if hasher.finalize() != crc {
            break;
        }
        max_seq = Some(max_seq.map_or(seq, |previous| previous.max(seq)));
        if seq >= base {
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
    Ok(WalScan {
        records,
        max_seq,
        valid_bytes: offset,
        bytes,
    })
}

/// 解析文件名 wal-<start_seq>.log 的起始序号。
fn wal_start_seq(name: &str) -> Option<u64> {
    let raw = name.strip_prefix("wal-")?.strip_suffix(".log")?;
    raw.parse().ok()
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
        let Some(name) = name.to_str() else { continue };
        if let Some(start) = wal_start_seq(name) {
            files.push((start, entry.path()));
        }
    }
    files.sort_by_key(|(start, _)| *start);
    Ok(files)
}

/// 删除所有起始序号 < seq 的 WAL 文件（其记录已被 seq 快照覆盖）。
pub fn delete_wal_files_before(dir: &Path, seq: u64) {
    for (start, path) in list_wal_files(dir).unwrap_or_default() {
        if start < seq {
            if let Err(err) = fs::remove_file(&path) {
                tracing::warn!(path = %path.display(), error = %err, "remove covered wal file failed");
            }
        }
    }
}

/// 单条记录写入后的持久化级别。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppendDurability {
    Flush,
    Sync,
}

/// WAL 追加器（单文件、单线程）。
pub struct WalWriter {
    path: PathBuf,
    file: Option<File>,
    seq: u64,
}

impl WalWriter {
    /// 从 start_seq 开始写新的 WAL 文件。
    pub fn create(dir: &Path, _shard_id: u32, start_seq: u64) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("create shard dir {}", dir.display()))?;
        let path = dir.join(format!("wal-{start_seq}.log"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("open wal {}", path.display()))?;
        Ok(Self {
            path,
            file: Some(file),
            seq: start_seq,
        })
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// 追加一条记录；由调用方选择成功回报前是否同步到磁盘。
    pub fn append(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        payload: &[u8],
        durability: AppendDurability,
    ) -> Result<()> {
        let frame = encode_frame(self.seq, ts, uid, op, payload);
        let file = self.file.as_mut().context("wal writer is closed")?;
        let result = file.write_all(&frame).and_then(|_| {
            if durability == AppendDurability::Sync {
                file.sync_all()
            } else {
                file.flush()
            }
        });
        if let Err(error) = result {
            // 可能已写入半帧；关闭 writer，禁止在坏尾部之后继续追加并确认新状态。
            self.close();
            return Err(error).with_context(|| format!("append wal {}", self.path.display()));
        }
        self.seq += 1;
        Ok(())
    }

    /// 关闭当前文件（换新文件前必须先关闭，Windows 上才能删除旧文件）。
    pub fn close(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.sync_all();
        }
    }
}

impl Drop for WalWriter {
    fn drop(&mut self) {
        self.close();
    }
}

/// 启动时从状态库检查点恢复的 WAL 尾部。
pub struct Recovery {
    pub pending: HashMap<String, Vec<PendingRecord>>,
    pub wal: WalWriter,
    pub next_seq: u64,
}
fn open_recovered_wal(
    dir: &Path,
    shard_id: u32,
    next_seq: u64,
    torn_tails: &HashMap<PathBuf, u64>,
) -> Result<WalWriter> {
    let path = dir.join(format!("wal-{next_seq}.log"));
    if let Some(&valid) = torn_tails.get(&path) {
        OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(valid))
            .with_context(|| format!("trim wal {}", path.display()))?;
    }
    WalWriter::create(dir, shard_id, next_seq)
}

/// 打开一个分片目录并恢复状态。
pub fn recover(dir: &Path, shard_id: u32, checkpoint: u64) -> Result<Recovery> {
    fs::create_dir_all(dir).with_context(|| format!("create shard dir {}", dir.display()))?;
    let base = checkpoint;
    let mut records = Vec::new();
    let mut covered = Vec::new();
    let mut torn_tails = HashMap::new();
    for (start, path) in list_wal_files(dir)? {
        let scan = match scan_wal(&path, base) {
            Ok(scan) => scan,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "read wal failed; skipping it");
                continue;
            }
        };
        if scan.valid_bytes < scan.bytes {
            tracing::warn!(
                path = %path.display(),
                bytes = scan.bytes,
                valid = scan.valid_bytes,
                "wal tail is torn; ignoring incomplete frame"
            );
        }
        if scan.max_seq.unwrap_or(start) < base {
            covered.push(path);
        } else if scan.valid_bytes < scan.bytes {
            torn_tails.insert(path, scan.valid_bytes);
        }
        records.extend(scan.records);
    }
    for path in covered {
        if let Err(err) = fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), error = %err, "remove covered wal file failed");
        }
    }
    records.sort_by_key(|(_, record)| record.seq);
    records.dedup_by_key(|(_, record)| record.seq);
    let next_seq = match records.last() {
        Some((_, record)) => record.seq.checked_add(1).context("WAL sequence overflow")?,
        None => base,
    };
    let mut pending: HashMap<String, Vec<PendingRecord>> = HashMap::new();
    for (uid, record) in records {
        pending.entry(uid).or_default().push(record);
    }
    let pending_records: usize = pending.values().map(Vec::len).sum();
    let wal = open_recovered_wal(dir, shard_id, next_seq, &torn_tails)?;
    tracing::info!(
        shard = shard_id,
        snapshot_seq = checkpoint,
        pending_records,
        next_seq,
        "recovered shard state"
    );
    Ok(Recovery {
        pending,
        wal,
        next_seq,
    })
}
