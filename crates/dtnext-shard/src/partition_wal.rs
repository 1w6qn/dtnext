//! DTL3 只记录已确定的结果，不接受业务命令。
use anyhow::{ensure, Context, Result};
use dtnext_state::PlayerState;
use dtnext_store::wal::Record;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub(super) const OP_APPLIED: u16 = u16::MAX;
const VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    operation: u16,
    state: AppliedState,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum AppliedState {
    Partitions { partitions: Map<String, Value> },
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

fn fits_receipt(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Object(fields) => remaining > 0 && fields.values().all(|v| fits_receipt(v, remaining - 1)),
        Value::Array(items) => remaining > 0 && items.iter().all(|v| fits_receipt(v, remaining - 1)),
        _ => true,
    }
}

pub(super) fn encode(operation: u16, state: AppliedState) -> Result<Vec<u8>> {
    ensure!(operation != OP_APPLIED, "reserved applied-state WAL operation");
    // 单独可解码的分区包进 Receipt、state、分区表之后仍须能被恢复端读取。
    for (key, value) in state.validate()? {
        ensure!(fits_receipt(value, dtnext_json::DEPTH_LIMIT - 3),
            "partition {key} exceeds applied WAL JSON depth limit");
    }
    Ok(serde_json::to_vec(&Receipt { version: VERSION, operation, state })?)
}

pub(super) fn decode(record: &Record) -> Result<AppliedState> {
    ensure!(record.op == OP_APPLIED, "unsupported WAL op {} at seq {}", record.op, record.seq);
    let receipt: Receipt = dtnext_json::from_slice(&record.payload).context("invalid applied-state WAL receipt")?;
    ensure!(receipt.version == VERSION && receipt.operation != OP_APPLIED, "unsupported applied-state WAL version or operation");
    Ok(receipt.state)
}
