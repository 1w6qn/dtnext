//! 通用存档设置回放；实际活动邀请由各组队服务处理。

use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::RuleError;

fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["invite"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn write_partition(state: &mut PlayerState, map: &Map<String, Value>) -> Result<(), RuleError> {
    state.set_value(&["invite"], Value::Object(map.clone()))?;
    Ok(())
}

fn object_mut<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    entry.as_object_mut().expect("object inserted above")
}

/// /invite/switchInviteAccept：写 closeAccept（operate == 0 表示关闭接受）。
pub fn switch_invite_accept(
    state: &mut PlayerState,
    invite_type: &str,
    invite_id: &str,
    operate: i64,
) -> Result<bool, RuleError> {
    if invite_type.is_empty() || invite_id.is_empty() {
        return Ok(false);
    }
    let mut map = read_partition(state);
    let by_type = object_mut(&mut map, invite_type);
    let entry = object_mut(by_type, invite_id);
    let close = operate == 0;
    let changed = entry.get("closeAccept").and_then(Value::as_bool) != Some(close);
    entry.insert("closeAccept".to_string(), Value::Bool(close));
    write_partition(state, &map)?;
    Ok(changed)
}
