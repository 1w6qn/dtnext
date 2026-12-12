//! DTL3 只记录已确定的结果，不接受业务命令。
use anyhow::{ensure, Context, Result};
use dtnext_state::{ChangedPartitions, PlayerState};
use dtnext_store::wal::Record;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub(super) const OP_APPLIED: u16 = u16::MAX;
const VERSION: u8 = 1;
// Receipt、state、分区表各占一层。
pub(super) const PARTITION_DEPTH: usize = dtnext_json::DEPTH_LIMIT - 3;
const LZ4_TAG: &[u8; 4] = b"LZ4\0";
// 小收据直接写 JSON。限制单次解压分配，超大导入快照也走原文。
const COMPRESS_RANGE: std::ops::RangeInclusive<usize> = 4096..=16 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt<P = Map<String, Value>> {
    version: u8,
    operation: u16,
    state: AppliedState<P>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum AppliedState<P = Map<String, Value>> {
    Partitions { partitions: P },
    Snapshot { snapshot: Value },
}

impl AppliedState {
    pub(super) fn validate(&self) -> Result<&Map<String, Value>> {
        let parts = match self {
            Self::Partitions { partitions } => partitions,
            Self::Snapshot { snapshot } => snapshot.as_object().context("applied WAL snapshot must be an object")?,
        };
        for (key, value) in parts {
            PlayerState::validate_restored_partition(key, value)?;
        }
        Ok(parts)
    }
}

pub(super) fn encode(operation: u16, state: AppliedState<ChangedPartitions>) -> Result<Vec<u8>> {
    ensure!(operation != OP_APPLIED, "reserved applied-state WAL operation");
    if let AppliedState::Snapshot { snapshot } = &state {
        for (key, value) in snapshot.as_object().context("applied WAL snapshot must be an object")? {
            PlayerState::validate_restored_partition(key, value)?;
            ensure!(dtnext_json::fits_depth(value, PARTITION_DEPTH),
                "partition {key} exceeds applied WAL JSON depth limit");
        }
    }
    let json = serde_json::to_vec(&Receipt { version: VERSION, operation, state })?;
    if COMPRESS_RANGE.contains(&json.len()) {
        let compressed = lz4_flex::compress_prepend_size(&json);
        let len = LZ4_TAG.len() + compressed.len();
        if len < json.len() {
            let mut payload = Vec::with_capacity(len);
            payload.extend_from_slice(LZ4_TAG);
            payload.extend_from_slice(&compressed);
            return Ok(payload);
        }
    }
    Ok(json)
}

pub(super) fn decode(record: &Record) -> Result<AppliedState> {
    ensure!(record.op == OP_APPLIED, "unsupported WAL op {} at seq {}", record.op, record.seq);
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
    ensure!(receipt.version == VERSION && receipt.operation != OP_APPLIED, "unsupported applied-state WAL version or operation");
    Ok(receipt.state)
}
