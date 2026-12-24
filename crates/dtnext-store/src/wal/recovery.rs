use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{ensure, Context, Result};

use super::{PendingPayload, PendingRecord, Record, WalWriter, LOG_MAGIC, WAL_HEADER_LEN};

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
            let record = Record {
                seq,
                uid: uid.to_owned(),
                op,
                payload,
            };
            validate(&record).with_context(|| format!("validate WAL sequence {seq}"))?;
            payload = record.payload;
        } else if matches!(mode, Scan::Index { base } if seq >= base) {
            let record = PendingRecord {
                seq,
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
    ensure!(
        offset == bytes || last_segment,
        "incomplete frame in sealed WAL at byte {offset}"
    );
    Ok(WalScan {
        records,
        end_seq,
        valid_bytes: offset,
        bytes,
    })
}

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
        let Some(raw) = lower
            .strip_prefix("wal-")
            .and_then(|s| s.strip_suffix(".log"))
        else {
            continue;
        };
        // 不能把损坏的段名当成没有日志，也不能把同一序号的别名当成新写段。
        let start = raw
            .parse::<u64>()
            .with_context(|| format!("invalid WAL segment name {name}"))?;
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

/// 预检覆盖所有段，不能因快照已覆盖而跳过格式检查。
pub fn validate_directory_format(dir: &Path) -> Result<()> {
    for (_, path) in list_wal_files(dir)? {
        let mut file = File::open(&path)?;
        let mut magic = [0; LOG_MAGIC.len()];
        let len = file.metadata()?.len().min(LOG_MAGIC.len() as u64) as usize;
        file.read_exact(&mut magic[..len])?;
        ensure!(
            magic[..len] == LOG_MAGIC[..len],
            "unsupported WAL generation in {}",
            path.display()
        );
    }
    Ok(())
}
/// 只读预检也校验已被快照覆盖的记录，不能修复尾帧。
pub fn validate_directory_records(
    dir: &Path,
    validate: impl Fn(&Record) -> Result<()>,
) -> Result<()> {
    let mut files = list_wal_files(dir)?.into_iter().peekable();
    while let Some((first, path)) = files.next() {
        scan_wal(
            &path,
            first,
            files.peek().is_none(),
            Scan::Validate(&validate),
        )
        .with_context(|| format!("validate WAL {}", path.display()))?;
    }
    Ok(())
}

/// 启动时从状态库检查点恢复的 WAL 尾部。
pub struct Recovery {
    pub pending: HashMap<String, Vec<PendingRecord>>,
    pub wal: WalWriter,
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
            let scan = scan_wal(
                &path,
                start,
                next_start.is_none(),
                Scan::Index { base: checkpoint },
            )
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

    pub fn pending_uids(&self, include: fn(u16) -> bool) -> impl Iterator<Item = &String> {
        self.pending
            .iter()
            .filter_map(move |(uid, rows)| rows.iter().any(|r| include(r.op)).then_some(uid))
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
            if *end > checkpoint
                && !self
                    .incomplete_tail
                    .as_ref()
                    .is_some_and(|(p, _)| p == path)
            {
                OpenOptions::new()
                    .write(true)
                    .open(path)
                    .and_then(|file| file.sync_all())
                    .with_context(|| format!("sync recovered WAL {}", path.display()))?;
            }
        }
        let path = self.dir.join(format!("wal-{}.log", self.next_seq));
        let existing = self.segments.iter().any(|(_, seen)| seen == &path);
        let mut wal = WalWriter::open(path, self.next_seq, existing)?;
        #[cfg(unix)]
        wal.sync_segment_entry()?;
        wal.previous = self
            .segments
            .into_iter()
            .filter(|(_, path)| path != &wal.path)
            .collect();
        wal.discard_covered(checkpoint);
        Ok(Recovery {
            pending: self.pending,
            wal,
        })
    }
}
