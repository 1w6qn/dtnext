//! Versioned applied state only: recovery never re-executes commands or consults content.
use anyhow::{ensure, Context, Result};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
pub(super) const OP_APPLIED: u16 = u16::MAX;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt { version: u8, operation: u16, state: AppliedState }
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum AppliedState { Partitions { partitions: Map<String, Value> }, Snapshot { snapshot: Value } }

pub(super) fn encode(operation: u16, partitions: Map<String, Value>) -> Result<Vec<u8>> {
    validate_parts(&partitions)?;
    Ok(serde_json::to_vec(&Receipt { version: 1, operation, state: AppliedState::Partitions { partitions } })?)
}
pub(super) fn encode_snapshot(operation: u16, snapshot: Value) -> Result<Vec<u8>> {
    validate_parts(snapshot.as_object().context("applied WAL snapshot must be an object")?)?;
    Ok(serde_json::to_vec(&Receipt { version: 1, operation, state: AppliedState::Snapshot { snapshot } })?)
}
/// Transitional live encoder interface, not a legacy recovery reader. Inputs must
/// already contain final partitions; source-command payloads fail before publication.
pub(super) fn normalize(operation: u16, bytes: &[u8]) -> Result<Vec<u8>> {
    if operation == OP_APPLIED { decode(bytes)?; return Ok(bytes.to_vec()); }
    let mut value: Value = dtnext_json::from_slice(bytes).context("applied WAL requires a final-state payload")?;
    let partitions = value.get_mut("partitions").and_then(Value::as_object_mut)
        .context("source-intent WAL is forbidden: final partitions are required")?;
    encode(operation, std::mem::take(partitions))
}
fn validate_parts(parts: &Map<String, Value>) -> Result<()> {
    let mut candidate = PlayerState::from_save_str("{}")?;
    for (key, value) in parts {
        ensure!(!key.is_empty() && !key.chars().any(char::is_control), "invalid applied WAL partition key");
        candidate.restore_partition(key, value.clone())?;
    }
    Ok(())
}
pub(super) fn decode(bytes: &[u8]) -> Result<Receipt> {
    let receipt: Receipt = dtnext_json::from_slice(bytes).context("invalid applied-state WAL receipt")?;
    ensure!(receipt.version == 1 && receipt.operation != OP_APPLIED, "unsupported applied-state WAL version or operation");
    match &receipt.state { AppliedState::Partitions { partitions } => validate_parts(partitions)?, AppliedState::Snapshot { snapshot } => validate_parts(snapshot.as_object().context("invalid WAL snapshot")?)? }
    Ok(receipt)
}
pub(super) fn is_snapshot(receipt: &Receipt) -> bool { matches!(receipt.state, AppliedState::Snapshot { .. }) }
pub(super) fn replay(state: &mut PlayerState, receipt: Receipt) -> Result<()> {
    match receipt.state {
        AppliedState::Partitions { partitions } => super::persist::apply_partitions(state, &partitions),
        AppliedState::Snapshot { snapshot } => { *state = PlayerState::from_save_shared(std::sync::Arc::new(serde_json::to_vec(&snapshot)?))?; Ok(()) }
    }
}