//! DTL3 只记录已确定的结果，不接受业务命令。
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::BTreeMap;
use dtnext_state::{ChangedPartitions, PartitionEncodeCache, PlayerState};
use dtnext_store::wal::Record;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::io::Write;
use std::sync::Arc;

pub(super) const OP_APPLIED: u16 = u16::MAX;
pub(super) const OP_APPLIED_AUX: u16 = OP_APPLIED - 1;
pub(super) const OP_AUX_ONLY: u16 = OP_APPLIED_AUX - 1;
pub(super) const AUX_NEXT: &str = "dtl3:aux-next";
pub(super) type AuxRows = BTreeMap<String, Option<Vec<u8>>>;
const VERSION: u8 = 1;
// Receipt、state、分区表各占一层。
pub(super) const PARTITION_DEPTH: usize = dtnext_json::DEPTH_LIMIT - 3;
const LZ4_TAG: &[u8; 4] = b"LZ4\0";
// 小收据直接写 JSON。限制单次解压分配，超大导入快照也走原文。
const COMPRESS_RANGE: std::ops::RangeInclusive<usize> = 4096..=16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt<S = AppliedState> {
    version: u8,
    operation: u16,
    state: S,
    #[serde(default)]
    aux: Vec<(String, Option<String>)>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum AppliedState<P = Map<String, Value>, S = Value> {
    Auxiliary,
    Partitions { partitions: P },
    Snapshot { snapshot: S },
}

pub(super) type PendingState = AppliedState<ChangedPartitions, EncodedSnapshot>;

impl PendingState {
    // Only used while this specific player has a prepared cross-shard exchange.
    pub(super) fn guarded_values(&self) -> Result<(bool, Map<String, Value>)> {
        match self {
            Self::Partitions { partitions } => {
                let mut body = Vec::new();
                partitions.append_json(&mut body, &mut PartitionEncodeCache::default())?;
                Ok((false, dtnext_json::from_slice(&body)?))
            }
            Self::Snapshot { snapshot } => Ok((true, dtnext_json::from_slice(&snapshot.bytes)?)),
            Self::Auxiliary => Ok((false, Map::new())),
        }
    }
}

/// 只接受已解码的快照，避免把未校验的导入字节直接拼入收据。
#[derive(Clone)]
pub(super) struct EncodedSnapshot {
    bytes: Arc<Vec<u8>>,
    parts: Arc<[(Arc<str>, std::ops::Range<usize>)]>,
}

pub(super) struct SeedTemplate {
    snapshot: EncodedSnapshot,
    uid_range: std::ops::Range<usize>,
    seed_uid: Option<String>,
}

impl SeedTemplate {
    pub(super) fn new(snapshot: &EncodedSnapshot, seed_uid: Option<String>) -> Result<Option<Self>> {
        const MAX_TEMPLATE_BYTES: usize = 16 * 1024 * 1024;
        let layout_bytes = snapshot
            .parts
            .len()
            .saturating_mul(std::mem::size_of::<(Arc<str>, std::ops::Range<usize>)>())
            .saturating_add(
                snapshot
                    .parts
                    .iter()
                    .map(|(key, _)| key.len())
                    .sum::<usize>(),
            );
        if snapshot.bytes.capacity().saturating_add(layout_bytes) > MAX_TEMPLATE_BYTES {
            return Ok(None);
        }
        #[derive(Deserialize)]
        struct Status<'a> {
            #[serde(borrow)]
            uid: &'a serde_json::value::RawValue,
        }
        // 借用完整 JSON 字符串的区间，避免同名字段、重复值或转义影响定位。
        let status = snapshot
            .parts
            .iter()
            .find(|(key, _)| key.as_ref() == "status")
            .context("missing seed status")?
            .1
            .clone();
        let profile: Status<'_> = serde_json::from_slice(&snapshot.bytes[status.clone()])?;
        let raw = profile.uid.get();
        let start = raw.as_ptr() as usize - snapshot.bytes.as_ptr() as usize;
        Ok(Some(Self {
            snapshot: snapshot.clone(),
            uid_range: start..start + raw.len(),
            seed_uid,
        }))
    }

    pub(super) fn instantiate(&self, uid: &str) -> Result<Option<EncodedSnapshot>> {
        if self.seed_uid.as_deref() == Some(uid) {
            return Ok(None);
        }
        let bytes = &self.snapshot.bytes;
        let mut out = Vec::with_capacity(bytes.len() - self.uid_range.len() + uid.len() + 2);
        out.extend_from_slice(&bytes[..self.uid_range.start]);
        serde_json::to_writer(&mut out, uid)?;
        let new_end = out.len();
        out.extend_from_slice(&bytes[self.uid_range.end..]);
        let parts = if new_end == self.uid_range.end {
            Arc::clone(&self.snapshot.parts)
        } else {
            let shift = |offset: usize| {
                if offset < self.uid_range.end {
                    offset
                } else {
                    new_end + (offset - self.uid_range.end)
                }
            };
            self.snapshot
                .parts
                .iter()
                .map(|(key, range)| (Arc::clone(key), shift(range.start)..shift(range.end)))
                .collect()
        };
        Ok(Some(EncodedSnapshot {
            bytes: Arc::new(out),
            parts,
        }))
    }
}

impl EncodedSnapshot {
    pub(super) fn new(snapshot: Value) -> Result<Self> {
        let object = snapshot
            .as_object()
            .context("applied WAL snapshot must be an object")?;
        validate_partitions(object)?;
        // Only Rust-serialized, validated Values can create this index. Raw imports and WAL
        // records still pass through the same envelope, partition and depth checks.
        let mut bytes = vec![b'{'];
        let mut parts = Vec::with_capacity(object.len());
        for (key, value) in object {
            if !parts.is_empty() {
                bytes.push(b',');
            }
            serde_json::to_writer(&mut bytes, key)?;
            bytes.push(b':');
            let start = bytes.len();
            serde_json::to_writer(&mut bytes, value)?;
            parts.push((Arc::from(key.as_str()), start..bytes.len()));
        }
        bytes.push(b'}');
        Ok(Self {
            bytes: Arc::new(bytes),
            parts: parts.into(),
        })
    }

    pub(super) fn player(&self) -> Result<PlayerState> {
        PlayerState::from_parts(
            self.parts
                .iter()
                .map(|(key, range)| (key.to_string(), self.bytes[range.clone()].to_vec()))
                .collect(),
        )
    }
}

fn validate_partitions(parts: &Map<String, Value>) -> Result<()> {
    for (key, value) in parts {
        PlayerState::validate_restored_partition(key, value)?;
        ensure!(dtnext_json::fits_depth(value, PARTITION_DEPTH),
            "partition {key} exceeds applied WAL JSON depth limit");
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Encoder {
    cache: PartitionEncodeCache,
    json: Vec<u8>,
    packed: Vec<u8>,
}

impl Encoder {
    pub(super) fn encode_frame(
        &mut self,
        prefix: usize,
        operation: u16,
        state: PendingState,
        aux: &AuxRows,
    ) -> Result<&mut [u8]> {
        ensure!(operation < OP_AUX_ONLY, "reserved applied-state WAL operation");
        // 大快照使用过的缓冲不留给后续小收据。压缩区保留已初始化的空间。
        for buffer in [&mut self.json, &mut self.packed] {
            if buffer.capacity() > 1024 * 1024 {
                *buffer = Vec::new();
            }
        }
        let json = &mut self.json;
        json.clear();
        json.resize(prefix, 0);
        match state {
            AppliedState::Auxiliary => {
                ensure!(!aux.is_empty(), "empty auxiliary WAL receipt");
                write!(json, r#"{{"version":{VERSION},"operation":{operation},"state":{{"kind":"auxiliary""#)?;
            }
            AppliedState::Partitions { partitions } => {
                write!(json, r#"{{"version":{VERSION},"operation":{operation},"state":{{"kind":"partitions","partitions":"#)?;
                partitions.append_json(json, &mut self.cache)?;
            }
            AppliedState::Snapshot { snapshot } => {
                write!(
                    json,
                    r#"{{"version":{VERSION},"operation":{operation},"state":{{"kind":"snapshot","snapshot":"#
                )?;
                json.extend_from_slice(&snapshot.bytes);
            }
        }
        json.push(b'}');
        if !aux.is_empty() {
            json.extend_from_slice(br#","aux":["#);
            for (index, (key, value)) in aux.iter().enumerate() {
                ensure!(key != AUX_NEXT && !key.is_empty(), "invalid joint WAL auxiliary key");
                if index != 0 { json.push(b','); }
                serde_json::to_writer(&mut *json, &(key, value.as_ref().map(|body| STANDARD.encode(body))))?;
            }
            json.push(b']');
        }
        json.push(b'}');
        let body = &json[prefix..];
        if COMPRESS_RANGE.contains(&body.len()) {
            let header = LZ4_TAG.len() + 4;
            let capacity = prefix + header + lz4_flex::block::get_maximum_output_size(body.len());
            if self.packed.len() < capacity {
                self.packed.resize(capacity, 0);
            }
            let payload = &mut self.packed[prefix..];
            let len = header + lz4_flex::block::compress_into(body, &mut payload[header..])?;
            if len < body.len() {
                payload[..LZ4_TAG.len()].copy_from_slice(LZ4_TAG);
                payload[LZ4_TAG.len()..header].copy_from_slice(&(body.len() as u32).to_le_bytes());
                return Ok(&mut self.packed[..prefix + len]);
            }
        }
        Ok(json)
    }
}

// DTL3's own snapshot producer writes this field order. A typed, tag-checked struct
// reads its Value directly instead of buffering the entire tree in serde's internally
// tagged enum and deserializing it again. Other layouts keep the general decoder.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum SnapshotTag {
    Snapshot,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectSnapshot {
    #[serde(rename = "kind")]
    _kind: SnapshotTag,
    snapshot: Value,
}

fn read_receipt(json: &[u8]) -> serde_json::Result<Receipt> {
    let canonical_snapshot = json
        .strip_prefix(br#"{"version":1,"operation":"#)
        .and_then(|s| s.iter().take(6).position(|b| *b == b',').map(|i| &s[i..]))
        .is_some_and(|s| s.starts_with(br#","state":{"kind":"snapshot","snapshot":"#));
    if canonical_snapshot {
        let Receipt {
            version,
            operation,
            state,
            aux,
        }: Receipt<DirectSnapshot> = serde_json::from_slice(json)?;
        return Ok(Receipt {
            version,
            operation,
            state: AppliedState::Snapshot {
                snapshot: state.snapshot,
            },
            aux,
        });
    }
    dtnext_json::from_slice(json)
}

fn decode(record: &Record) -> Result<(AppliedState, AuxRows)> {
    ensure!(matches!(record.op, OP_APPLIED | OP_APPLIED_AUX | OP_AUX_ONLY), "unsupported WAL op {} at seq {}", record.op, record.seq);
    let decoded;
    let json = if let Some(packed) = record.payload.strip_prefix(LZ4_TAG) {
        let (size, block) = packed.split_at_checked(4).context("truncated LZ4 receipt header")?;
        let len = u32::from_le_bytes(size.try_into()?) as usize;
        ensure!(COMPRESS_RANGE.contains(&len) && record.payload.len() < len,
            "invalid LZ4 receipt length at seq {}", record.seq);
        decoded = lz4_flex::decompress(block, len).context("invalid LZ4 receipt block")?;
        ensure!(decoded.len() == len, "LZ4 receipt length mismatch at seq {}", record.seq);
        decoded.as_slice()
    } else {
        &record.payload
    };
    let receipt = read_receipt(json).context("invalid applied-state WAL receipt")?;
    ensure!(
        receipt.version == VERSION && receipt.operation < OP_AUX_ONLY,
        "unsupported applied-state WAL version or operation"
    );
    ensure!(
        (record.op != OP_APPLIED) == !receipt.aux.is_empty()
            && (record.op == OP_AUX_ONLY) == matches!(&receipt.state, AppliedState::Auxiliary),
        "invalid auxiliary WAL envelope at {}",
        record.seq
    );
    let mut rows = AuxRows::new();
    for (key, value) in receipt.aux {
        ensure!(!key.is_empty() && key != AUX_NEXT, "invalid joint WAL auxiliary key at {}", record.seq);
        let value = value.map(|encoded| STANDARD.decode(encoded)).transpose().context("invalid joint WAL auxiliary bytes")?;
        ensure!(rows.insert(key, value).is_none(), "duplicate joint WAL auxiliary key at {}", record.seq);
    }
    Ok((receipt.state, rows))
}

pub(super) fn auxiliary(record: &Record) -> Result<AuxRows> {
    Ok(decode(record)?.1)
}

pub(super) fn validate_record(record: &Record) -> Result<()> {
    match decode(record)?.0 {
        AppliedState::Auxiliary => Ok(()),
        AppliedState::Partitions { partitions } => validate_partitions(&partitions),
        AppliedState::Snapshot { snapshot } => {
            validate_partitions(snapshot.as_object().context("applied WAL snapshot must be an object")?)
        }
    }
}

/// 整段恢复独占候选态，任意一帧失败都丢弃它。
pub(super) fn restore(
    uid: &str,
    mut state: Option<PlayerState>,
    records: impl Iterator<Item = Result<Record>>,
) -> Result<(PlayerState, bool)> {
    let mut full_save = false;
    for record in records {
        let record = record?;
        match decode(&record).with_context(|| format!("decode WAL seq {} for uid {uid}", record.seq))?.0 {
            AppliedState::Auxiliary => anyhow::bail!("auxiliary-only record in player restoration for {uid}"),
            AppliedState::Partitions { partitions } => {
                let player = state.as_mut().with_context(|| {
                    format!("missing initial snapshot for uid {uid} at WAL seq {}", record.seq)
                })?;
                for (key, value) in partitions {
                    player.restore_partition(&key, value)
                        .with_context(|| format!("restore {key} for uid {uid} at WAL seq {}", record.seq))?;
                }
            }
            AppliedState::Snapshot { snapshot } => {
                state = Some(EncodedSnapshot::new(snapshot)?.player()?);
                full_save = true;
            }
        }
    }
    Ok((state.with_context(|| format!("missing initial player snapshot for uid {uid}"))?, full_save))
}
