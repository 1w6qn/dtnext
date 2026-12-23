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
struct Receipt {
    version: u8,
    operation: u16,
    state: AppliedState,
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
            Self::Snapshot { snapshot } => Ok((true, dtnext_json::from_slice(&snapshot.0)?)),
            Self::Auxiliary => Ok((false, Map::new())),
        }
    }
}

/// 只接受已解码的快照，避免把未校验的导入字节直接拼入收据。
pub(super) struct EncodedSnapshot(Arc<Vec<u8>>);

pub(super) struct SeedTemplate {
    snapshot: EncodedSnapshot,
    uid_range: std::ops::Range<usize>,
    seed_uid: Option<String>,
}

impl SeedTemplate {
    pub(super) fn new(snapshot: &EncodedSnapshot, seed_uid: Option<String>) -> Result<Option<Self>> {
        const MAX_TEMPLATE_BYTES: usize = 16 * 1024 * 1024;
        if snapshot.0.len() > MAX_TEMPLATE_BYTES {
            return Ok(None);
        }
        #[derive(Deserialize)]
        struct Root<'a> {
            #[serde(borrow)]
            status: Status<'a>,
        }
        #[derive(Deserialize)]
        struct Status<'a> {
            #[serde(borrow)]
            uid: &'a serde_json::value::RawValue,
        }
        // 借用完整 JSON 字符串的区间，避免同名字段、重复值或转义影响定位。
        let root: Root<'_> = serde_json::from_slice(&snapshot.0)?;
        let raw = root.status.uid.get();
        let start = raw.as_ptr() as usize - snapshot.0.as_ptr() as usize;
        Ok(Some(Self {
            snapshot: EncodedSnapshot(Arc::clone(&snapshot.0)),
            uid_range: start..start + raw.len(),
            seed_uid,
        }))
    }

    pub(super) fn instantiate(&self, uid: &str) -> Result<Option<EncodedSnapshot>> {
        if self.seed_uid.as_deref() == Some(uid) {
            return Ok(None);
        }
        let bytes = &self.snapshot.0;
        let mut out = Vec::with_capacity(bytes.len() - self.uid_range.len() + uid.len() + 2);
        out.extend_from_slice(&bytes[..self.uid_range.start]);
        serde_json::to_writer(&mut out, uid)?;
        out.extend_from_slice(&bytes[self.uid_range.end..]);
        Ok(Some(EncodedSnapshot(Arc::new(out))))
    }
}

impl EncodedSnapshot {
    pub(super) fn new(snapshot: Value) -> Result<Self> {
        validate_partitions(snapshot.as_object().context("applied WAL snapshot must be an object")?)?;
        Ok(Self(Arc::new(serde_json::to_vec(&snapshot)?)))
    }

    pub(super) fn player(&self) -> Result<PlayerState> {
        PlayerState::from_save_shared(Arc::clone(&self.0))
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
                write!(json, r#"{{"version":{VERSION},"operation":{operation},"state":{{"kind":"snapshot","snapshot":"#)?;
                json.extend_from_slice(&snapshot.0);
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
    let receipt: Receipt = dtnext_json::from_slice(json).context("invalid applied-state WAL receipt")?;
    ensure!(receipt.version == VERSION && receipt.operation < OP_AUX_ONLY, "unsupported applied-state WAL version or operation");
    ensure!((record.op != OP_APPLIED) == !receipt.aux.is_empty()
        && (record.op == OP_AUX_ONLY) == matches!(&receipt.state, AppliedState::Auxiliary),
        "invalid auxiliary WAL envelope at {}", record.seq);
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
