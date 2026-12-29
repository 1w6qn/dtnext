use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{ensure, Context, Result};

use super::frame::{Header, Payload};

#[derive(Debug)]
pub struct Record<'a> {
    pub seq: u64,
    pub uid: &'a str,
    pub op: u16,
    pub payload: &'a [u8],
}

pub struct PendingRecord {
    seq: u64,
    op: u16,
    path: Arc<PathBuf>,
    offset: u64,
    payload: Payload,
}

impl PendingRecord {
    pub(super) fn new(path: &Arc<PathBuf>, start: u64, seq: u64, header: Header) -> Self {
        Self {
            seq,
            op: header.op,
            path: Arc::clone(path),
            offset: start + header.prefix_len(),
            payload: header.payload,
        }
    }

    pub fn operation(&self) -> u16 {
        self.op
    }
}

struct SegmentReader<'a> {
    path: &'a Path,
    file: File,
    len: u64,
}

impl<'a> SegmentReader<'a> {
    fn open(path: &'a Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("open wal {}", path.display()))?;
        let len = file.metadata()?.len();
        Ok(Self { path, file, len })
    }

    fn read<'b>(&mut self, row: &PendingRecord, buffer: &'b mut Vec<u8>) -> Result<&'b [u8]> {
        ensure!(
            row.offset <= self.len && u64::from(row.payload.len) <= self.len - row.offset,
            "truncated wal {} at seq {}",
            self.path.display(),
            row.seq
        );
        self.file.seek(SeekFrom::Start(row.offset))?;
        row.payload.read(&mut self.file, buffer, row.seq)
    }
}

/// 先按水位和帧类型筛选，再借用同一缓冲逐帧解码。同一玩家的记录按日志顺序排列。
pub fn visit_pending(
    uid: &str,
    records: &[PendingRecord],
    base: u64,
    include: fn(u16) -> bool,
    mut visit: impl FnMut(Record<'_>) -> Result<()>,
) -> Result<()> {
    let mut segment: Option<SegmentReader<'_>> = None;
    let mut buffer = Vec::new();
    for row in &records[records.partition_point(|r| r.seq < base)..] {
        if !include(row.op) {
            continue;
        }
        let path = row.path.as_path();
        if segment.as_ref().is_none_or(|reader| reader.path != path) {
            segment = Some(SegmentReader::open(path)?);
        }
        let payload = segment
            .as_mut()
            .expect("segment is open")
            .read(row, &mut buffer)
            .with_context(|| format!("read wal {} seq {}", path.display(), row.seq))?;
        visit(Record {
            seq: row.seq,
            uid,
            op: row.op,
            payload,
        })?;
    }
    Ok(())
}
