use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};

#[derive(Debug)]
pub struct Record {
    pub seq: u64,
    pub uid: String,
    pub op: u16,
    pub payload: Vec<u8>,
}

pub struct PendingRecord {
    pub(super) seq: u64,
    pub(super) op: u16,
    pub(super) payload: PendingPayload,
}

pub(super) enum PendingPayload {
    Wal {
        path: Arc<PathBuf>,
        offset: u64,
        len: u32,
        crc: u32,
    },
    Owned(Vec<u8>),
}

impl PendingRecord {
    pub fn operation(&self) -> u16 {
        self.op
    }

    pub fn owned(seq: u64, op: u16, payload: Vec<u8>) -> Self {
        Self {
            seq,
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
    selected_records(uid, records, base, |_| true)
}

/// Select a result category by its framing before reading or decompressing any player data.
pub fn selected_records<'a>(
    uid: &'a str,
    records: &'a [PendingRecord],
    base: u64,
    include: fn(u16) -> bool,
) -> impl Iterator<Item = Result<Record>> + 'a {
    let mut current_file: Option<(&'a Path, File, u64)> = None;
    records
        .iter()
        .filter(move |record| record.seq >= base && include(record.op))
        .map(move |record| {
            let payload = match &record.payload {
                PendingPayload::Owned(payload) => payload.clone(),
                PendingPayload::Wal {
                    path,
                    offset,
                    len,
                    crc,
                } => {
                    if current_file
                        .as_ref()
                        .is_none_or(|(open, _, _)| *open != path.as_path())
                    {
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
                        .with_context(|| {
                            format!("read wal {} seq {}", path.display(), record.seq)
                        })?;
                    if crc32fast::hash(&payload) != *crc {
                        bail!("invalid CRC in wal {} seq {}", path.display(), record.seq);
                    }
                    payload
                }
            };
            Ok(Record {
                seq: record.seq,
                uid: uid.to_owned(),
                op: record.op,
                payload,
            })
        })
}
