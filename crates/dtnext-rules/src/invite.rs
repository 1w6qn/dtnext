//! 邀请（/invite/* 4 个端点）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/multiplayer/multiplayer-actions.ts：
//! 存档 invite 分区是 {inviteType: {inviteId: {closeAccept, newInvite, inviteList}}}，
//! inviteList 元素为客户端 PlayerInviteInfo {uid, idx, ts, msg[]}。
//!
//! - switchInviteAccept：写 invite[type][id].closeAccept = (operate == 0)，operate 非 0 表示接受；
//! - processInvite：从 invite[type][id].inviteList 里删掉 (uid == fromUid && idx == fromIdx) 的那条，
//!   缺失/定位键不全时幂等空操作；
//! - refreshInviteList / sendInvite 无状态可写：客户端 refresh 的响应类型是 PlayerEmptyDeltaResponse
//!   （只回增量），sendInvite 回 result:0 + 增量，两者都不臆造存档字段。
//!
//! invite 分区含数组，状态层会把整体写入落成 Raw 叶子，故一律整体读改写。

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

/// /invite/processInvite：从收件箱里移除被处理的那条邀请。
pub fn process_invite(
    state: &mut PlayerState,
    invite_type: &str,
    invite_id: &str,
    from_uid: &str,
    from_idx: i64,
) -> Result<bool, RuleError> {
    if invite_type.is_empty() || invite_id.is_empty() || from_uid.is_empty() || from_idx < 0 {
        return Ok(false);
    }
    let mut map = read_partition(state);
    let Some(by_type) = map.get_mut(invite_type).and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let Some(entry) = by_type.get_mut(invite_id).and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let Some(list) = entry.get_mut("inviteList").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let before = list.len();
    list.retain(|slot| {
        let Some(item) = slot.as_object() else {
            return true;
        };
        let uid = item.get("uid").and_then(Value::as_str).unwrap_or("");
        let idx = item.get("idx").and_then(Value::as_i64).unwrap_or(-1);
        !(uid == from_uid && idx == from_idx)
    });
    if list.len() == before {
        return Ok(false);
    }
    write_partition(state, &map)?;
    Ok(true)
}
