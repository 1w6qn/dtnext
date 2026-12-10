//! Shop commits share the same applied-partition result as every other mutation.
use anyhow::Result;
use dtnext_state::PlayerState;
use serde_json::{json, Value};
pub(super) fn receipt(before: &mut PlayerState, after: &mut PlayerState) -> Result<Value> {
    Ok(json!({"partitions": super::persist::changed_partitions(before, after)}))
}