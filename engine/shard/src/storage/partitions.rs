//! DTL3 只记录已确定的结果，不接受业务命令。
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dtnext_state::{ChangedPartitions, PartitionEncodeCache, PlayerState};
use dtnext_store::wal::{self, PendingRecord, Record};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;

pub(crate) const OP_APPLIED: u16 = u16::MAX;
pub(crate) const OP_APPLIED_AUX: u16 = OP_APPLIED - 1;
pub(crate) const OP_AUX_ONLY: u16 = OP_APPLIED_AUX - 1;
pub(crate) const AUX_NEXT: &str = "dtl3:aux-next";
pub(crate) type AuxRows = BTreeMap<String, Option<Vec<u8>>>;
const VERSION: u8 = 1;
// Receipt、state、分区表各占一层。
pub(crate) const PARTITION_DEPTH: usize = dtnext_json::DEPTH_LIMIT - 3;
const LZ4_TAG: &[u8; 4] = b"LZ4\0";
// 小收据直接写 JSON。限制单次解压分配，超大导入快照也走原文。
const COMPRESS_RANGE: std::ops::RangeInclusive<usize> = 4096..=16 * 1024 * 1024;

pub(crate) enum AppliedState<P, S> {
    Auxiliary,
    Partitions { partitions: P },
    Snapshot { snapshot: S },
}

pub(crate) type PendingState = AppliedState<ChangedPartitions, EncodedSnapshot>;

impl<P, S> AppliedState<P, S> {
    pub(crate) fn frame_kind(&self, has_aux: bool) -> Result<u16> {
        match (self, has_aux) {
            (Self::Auxiliary, false) => anyhow::bail!("empty auxiliary WAL receipt"),
            (Self::Auxiliary, true) => Ok(OP_AUX_ONLY),
            (_, true) => Ok(OP_APPLIED_AUX),
            (_, false) => Ok(OP_APPLIED),
        }
    }
}

impl PendingState {
    // 只有存在跨分片交换预约时才需要展开分区。
    pub(crate) fn guarded_values(&self) -> Result<(bool, Map<String, Value>)> {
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
pub(crate) struct EncodedSnapshot {
    bytes: Arc<Vec<u8>>,
    parts: Arc<[(Arc<str>, std::ops::Range<usize>)]>,
}

pub(crate) struct SeedTemplate {
    snapshot: EncodedSnapshot,
    uid_range: std::ops::Range<usize>,
    seed_uid: Option<String>,
}

impl SeedTemplate {
    pub(crate) fn new(
        snapshot: &EncodedSnapshot,
        seed_uid: Option<String>,
    ) -> Result<Option<Self>> {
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

    pub(crate) fn instantiate(&self, uid: &str) -> Result<Option<EncodedSnapshot>> {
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
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|(key, _)| key.as_ref())
    }

    pub(crate) fn new(snapshot: Value) -> Result<Self> {
        let Value::Object(object) = snapshot else {
            anyhow::bail!("applied WAL snapshot must be an object");
        };
        Self::encode(object.into_iter().map(Ok))
    }

    pub(crate) fn from_player(player: &PlayerState) -> Result<Self> {
        // 导档和回滚只展开一个分区，避免同时持有整档字节和解码后的两份存档。
        let mut scratch = Vec::new();
        Self::encode(player.partition_keys().map(|key| {
            scratch.clear();
            player.append_partition_json(key, &mut scratch);
            Ok((key, dtnext_json::from_slice(&scratch)?))
        }))
    }

    fn encode<K: AsRef<str>>(values: impl Iterator<Item = Result<(K, Value)>>) -> Result<Self> {
        let mut bytes = vec![b'{'];
        let mut parts = Vec::with_capacity(values.size_hint().0);
        for entry in values {
            let (key, value) = entry?;
            let key = key.as_ref();
            validate_partition(key, &value)?;
            if !parts.is_empty() {
                bytes.push(b',');
            }
            serde_json::to_writer(&mut bytes, key)?;
            bytes.push(b':');
            let start = bytes.len();
            serde_json::to_writer(&mut bytes, &value)?;
            parts.push((Arc::from(key), start..bytes.len()));
        }
        bytes.push(b'}');
        Ok(Self {
            bytes: Arc::new(bytes),
            parts: parts.into(),
        })
    }

    pub(crate) fn player(&self) -> Result<PlayerState> {
        PlayerState::from_parts(
            self.parts
                .iter()
                .map(|(key, range)| (key.to_string(), self.bytes[range.clone()].to_vec()))
                .collect(),
        )
    }
}

fn validate_partition(key: &str, value: &Value) -> Result<()> {
    PlayerState::validate_restored_partition(key, value)?;
    if key == dtnext_state::EXT_PARTITION {
        dtnext_store::validate_snapshot_extensions(value)?;
    }
    ensure!(
        dtnext_json::fits_depth(value, PARTITION_DEPTH),
        "partition {key} exceeds applied WAL JSON depth limit"
    );
    Ok(())
}

pub(crate) fn player_from_partitions(parts: Map<String, Value>) -> Result<PlayerState> {
    let parts = parts
        .into_iter()
        .map(|(key, value)| serde_json::to_vec(&value).map(|bytes| (key, bytes)))
        .collect::<serde_json::Result<_>>()?;
    PlayerState::from_parts(parts)
}

#[derive(Default)]
pub(crate) struct Encoder {
    cache: PartitionEncodeCache,
    json: Vec<u8>,
    packed: Vec<u8>,
}

impl Encoder {
    pub(crate) fn encode_frame(
        &mut self,
        prefix: usize,
        operation: u16,
        state: PendingState,
        aux: &AuxRows,
    ) -> Result<&mut [u8]> {
        ensure!(
            operation < OP_AUX_ONLY,
            "reserved applied-state WAL operation"
        );
        // 大快照使用过的缓冲不留给后续小收据。压缩区保留已初始化的空间。
        for buffer in [&mut self.json, &mut self.packed] {
            if buffer.capacity() > 1024 * 1024 {
                *buffer = Vec::new();
            }
        }
        let json = &mut self.json;
        json.clear();
        json.resize(prefix, 0);
        write!(
            json,
            r#"{{"version":{VERSION},"operation":{operation},"state":{{"kind":"#
        )?;
        match state {
            AppliedState::Auxiliary => json.extend_from_slice(br#""auxiliary""#),
            AppliedState::Partitions { partitions } => {
                json.extend_from_slice(br#""partitions","partitions":"#);
                partitions.append_json(json, &mut self.cache)?;
            }
            AppliedState::Snapshot { snapshot } => {
                json.extend_from_slice(br#""snapshot","snapshot":"#);
                json.extend_from_slice(&snapshot.bytes);
            }
        }
        json.push(b'}');
        if !aux.is_empty() {
            json.extend_from_slice(br#","aux":["#);
            for (index, (key, value)) in aux.iter().enumerate() {
                ensure!(
                    key != AUX_NEXT && !key.is_empty(),
                    "invalid joint WAL auxiliary key"
                );
                if index != 0 {
                    json.push(b',');
                }
                json.push(b'[');
                serde_json::to_writer(&mut *json, key)?;
                json.push(b',');
                if let Some(bytes) = value {
                    json.push(b'"');
                    let mut writer = base64::write::EncoderWriter::new(&mut *json, &STANDARD);
                    writer.write_all(bytes)?;
                    writer.finish()?.push(b'"');
                } else {
                    json.extend_from_slice(b"null");
                }
                json.push(b']');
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

// 一次读取固定字段和内容，避免内部标签枚举缓存整棵 JSON 树。只取辅助行时可跳过玩家正文。
#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "P: Deserialize<'de>"))]
struct Receipt<P> {
    version: u8,
    operation: u16,
    state: StateFields<P>,
    #[serde(default)]
    aux: Vec<(String, Option<String>)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum StateKind {
    Auxiliary,
    Partitions,
    Snapshot,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "P: Deserialize<'de>"))]
struct StateFields<P> {
    kind: StateKind,
    #[serde(default, deserialize_with = "present")]
    partitions: Option<P>,
    #[serde(default, deserialize_with = "present")]
    snapshot: Option<P>,
}

// 必须区分字段缺席和显式 null，显式值始终交给目标类型校验。
fn present<'de, D: serde::Deserializer<'de>, P: Deserialize<'de>>(
    input: D,
) -> Result<Option<P>, D::Error> {
    P::deserialize(input).map(Some)
}

impl<P> StateFields<P> {
    fn into_state(self) -> Result<AppliedState<P, P>> {
        match (self.kind, self.partitions, self.snapshot) {
            (StateKind::Auxiliary, None, None) => Ok(AppliedState::Auxiliary),
            (StateKind::Partitions, Some(partitions), None) => {
                Ok(AppliedState::Partitions { partitions })
            }
            (StateKind::Snapshot, None, Some(snapshot)) => Ok(AppliedState::Snapshot { snapshot }),
            _ => anyhow::bail!("invalid applied-state WAL fields"),
        }
    }
}

type Partitions = Map<String, Value>;

fn decode<P: serde::de::DeserializeOwned>(
    record: &Record<'_>,
) -> Result<(AppliedState<P, P>, AuxRows)> {
    ensure!(
        matches!(record.op, OP_APPLIED | OP_APPLIED_AUX | OP_AUX_ONLY),
        "unsupported WAL op {} at seq {}",
        record.op,
        record.seq
    );
    let decoded;
    let json = if let Some(packed) = record.payload.strip_prefix(LZ4_TAG) {
        let (size, block) = packed
            .split_at_checked(4)
            .context("truncated LZ4 receipt header")?;
        let len = u32::from_le_bytes(size.try_into()?) as usize;
        ensure!(
            COMPRESS_RANGE.contains(&len) && record.payload.len() < len,
            "invalid LZ4 receipt length at seq {}",
            record.seq
        );
        decoded = lz4_flex::decompress(block, len).context("invalid LZ4 receipt block")?;
        ensure!(
            decoded.len() == len,
            "LZ4 receipt length mismatch at seq {}",
            record.seq
        );
        decoded.as_slice()
    } else {
        record.payload
    };
    let receipt: Receipt<P> =
        serde_json::from_slice(json).context("invalid applied-state WAL receipt")?;
    ensure!(
        receipt.version == VERSION && receipt.operation < OP_AUX_ONLY,
        "unsupported applied-state WAL version or operation"
    );
    let state = receipt.state.into_state()?;
    ensure!(
        state.frame_kind(!receipt.aux.is_empty())? == record.op,
        "invalid auxiliary WAL envelope at {}",
        record.seq
    );
    let mut rows = AuxRows::new();
    for (key, value) in receipt.aux {
        ensure!(
            !key.is_empty() && key != AUX_NEXT,
            "invalid joint WAL auxiliary key at {}",
            record.seq
        );
        let value = value
            .map(|encoded| STANDARD.decode(encoded))
            .transpose()
            .context("invalid joint WAL auxiliary bytes")?;
        ensure!(
            rows.insert(key, value).is_none(),
            "duplicate joint WAL auxiliary key at {}",
            record.seq
        );
    }
    Ok((state, rows))
}

pub(crate) fn auxiliary(record: &Record<'_>) -> Result<AuxRows> {
    Ok(decode::<serde::de::IgnoredAny>(record)?.1)
}

pub(crate) fn validate_record(record: &Record<'_>) -> Result<()> {
    match decode::<Partitions>(record)?.0 {
        AppliedState::Auxiliary => Ok(()),
        AppliedState::Partitions { partitions }
        | AppliedState::Snapshot {
            snapshot: partitions,
        } => partitions
            .iter()
            .try_for_each(|(key, value)| validate_partition(key, value)),
    }
}

/// 整段恢复独占候选态，任意一帧失败都丢弃它。
pub(crate) fn restore(
    uid: &str,
    mut state: Option<PlayerState>,
    records: &[PendingRecord],
    base: u64,
) -> Result<(PlayerState, bool)> {
    let mut full_save = false;
    wal::visit_pending(
        uid,
        records,
        base,
        |_| true,
        |record| {
            let (applied, _) = decode::<Partitions>(&record)
                .with_context(|| format!("decode WAL seq {} for uid {uid}", record.seq))?;
            match applied {
                AppliedState::Auxiliary => {
                    anyhow::bail!("auxiliary-only record in player restoration for {uid}")
                }
                AppliedState::Partitions { partitions } => {
                    let player = state.as_mut().with_context(|| {
                        format!(
                            "missing initial snapshot for uid {uid} at WAL seq {}",
                            record.seq
                        )
                    })?;
                    for (key, value) in partitions {
                        player.restore_partition(&key, value).with_context(|| {
                            format!("restore {key} for uid {uid} at WAL seq {}", record.seq)
                        })?;
                    }
                }
                AppliedState::Snapshot { snapshot } => {
                    snapshot
                        .iter()
                        .try_for_each(|(key, value)| validate_partition(key, value))?;
                    state = Some(player_from_partitions(snapshot)?);
                    full_save = true;
                }
            }
            Ok(())
        },
    )?;
    Ok((
        state.with_context(|| format!("missing initial player snapshot for uid {uid}"))?,
        full_save,
    ))
}
