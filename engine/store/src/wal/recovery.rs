use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{ensure, Context, Result};

use super::frame::{Header, LOG_MAGIC};
use super::{PendingRecord, Record, WalWriter};

struct WalScan {
    end_seq: u64,
    valid_bytes: u64,
    bytes: u64,
}

enum Scan<'a> {
    Validate(&'a dyn Fn(&Record<'_>) -> Result<()>),
    Index {
        base: u64,
        first_expected: Option<u64>,
        pending: &'a mut HashMap<String, Vec<PendingRecord>>,
    },
}

/// 数据库打开前预检全部收据，取得检查点后只索引未覆盖的帧。两次扫描都核对完整性。
fn scan_wal(path: &Path, start: u64, last_segment: bool, mut mode: Scan<'_>) -> Result<WalScan> {
    let file = File::open(path).with_context(|| format!("open wal {}", path.display()))?;
    let bytes = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let path = Arc::new(path.to_owned());
    let mut seq = start;
    let mut offset = 0;
    let mut uid_buffer = Vec::new();
    let mut buffer = match mode {
        Scan::Index { .. } => vec![0; 64 * 1024],
        Scan::Validate(_) => Vec::new(),
    };
    while offset < bytes {
        let Some(header) = Header::read(&mut reader, offset, bytes - offset, seq)? else {
            break;
        };
        if header.prefix_len() > bytes - offset {
            break;
        }
        let uid = header.read_uid(&mut reader, &mut uid_buffer, seq)?;
        let body = offset + header.prefix_len();
        let len = u64::from(header.payload.len);
        if len > bytes - body {
            break;
        }

        match &mut mode {
            Scan::Validate(validate) => {
                let payload = header.payload.read(&mut reader, &mut buffer, seq)?;
                validate(&Record {
                    seq,
                    uid,
                    op: header.op,
                    payload,
                })
                .with_context(|| format!("validate WAL sequence {seq}"))?;
            }
            Scan::Index {
                base,
                first_expected,
                pending,
            } => {
                header.payload.scan(&mut reader, &mut buffer, seq)?;
                if seq >= *base {
                    if let Some(expected) = first_expected.take() {
                        ensure!(
                            seq == expected,
                            "expected WAL sequence {expected}, found {seq} in {}",
                            path.display()
                        );
                    }
                    let record = PendingRecord::new(&path, offset, seq, header);
                    if let Some(rows) = pending.get_mut(uid) {
                        rows.push(record);
                    } else {
                        pending.insert(uid.to_owned(), vec![record]);
                    }
                }
            }
        }
        seq = seq.checked_add(1).context("WAL sequence overflow")?;
        offset = body + len;
    }
    ensure!(
        offset == bytes || last_segment,
        "incomplete frame in sealed WAL at byte {offset}"
    );
    Ok(WalScan {
        end_seq: seq,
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
    validate: impl Fn(&Record<'_>) -> Result<()>,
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
                Scan::Index {
                    base: checkpoint,
                    first_expected: Some(plan.next_seq),
                    pending: &mut plan.pending,
                },
            )
            .with_context(|| format!("scan WAL {}", path.display()))?;
            plan.next_seq = plan.next_seq.max(scan.end_seq);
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
        self.pending.iter().filter_map(move |(uid, rows)| {
            rows.iter().any(|r| include(r.operation())).then_some(uid)
        })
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
            .filter(|(_, path)| path != wal.path.as_ref())
            .collect();
        wal.discard_covered(checkpoint);
        Ok(Recovery {
            pending: self.pending,
            wal,
        })
    }
}
