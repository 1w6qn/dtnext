//! 私人宿舍 owners 与干员 privateRooms 必须双向一一对应，换人前先校验两份干员表。
//! 客户端字段为 charInsId，也接受 charInstId。BuildingPrivateSelectIndexState 以 -1 清空归属，
//! 其他非正数均无效，避免写入 owners:[null]。

use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// 私人宿舍在 building.rooms 下的房间类型键。
pub const PRIVATE_ROOMS: &str = "PRIVATE";
/// 房间无人时的干员 id 哨兵值。
pub const EMPTY_CHAR_INST: i64 = -1;

/// setPrivateDormOwner 的业务拒绝：HTTP 200 + 空 delta，不写状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DormReject {
    /// 私人宿舍槽位不存在（客户端持有过期布局）。
    UnknownPrivateRoom,
    /// 请求既没有 charInstId 也没有 charInsId。
    MissingCharInst,
    /// 非正数且不是客户端的清空哨兵 -1。
    InvalidCharInst,
    /// 正数 owner 不属于玩家干员，或没有对应基建干员状态。
    UnknownCharInst,
}

/// 一次私人宿舍归属设置的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SetDormOwnerOutcome {
    /// 是否真的改了状态（同值写入为 false，不产生 delta）。
    pub changed: bool,
    /// 业务拒绝原因；Some 时 changed 必为 false。
    pub reject: Option<DormReject>,
}

/// 读字符串数组（缺失/类型不符时返回空数组）。
fn string_list(value: Option<Value>) -> Vec<String> {
    value
        .and_then(|value| {
            value.as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// 读写整型数组（缺失/类型不符时返回空数组）。
fn int_list(value: Option<Value>) -> Vec<i64> {
    value
        .and_then(|value| {
            value
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_i64).collect())
        })
        .unwrap_or_default()
}

/// 把整型数组转成 JSON 数组。
fn int_values(items: &[i64]) -> Value {
    Value::Array(items.iter().map(|id| Value::from(*id)).collect())
}

/// 把字符串数组转成 JSON 数组。
fn string_values(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(item.clone()))
            .collect(),
    )
}
pub fn set_private_dorm_owner(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: Option<i64>,
) -> Result<SetDormOwnerOutcome, RuleError> {
    let private = state
        .get(&["building", "rooms", PRIVATE_ROOMS])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if !private.contains_key(slot_id) {
        tracing::warn!(slot = slot_id, "setPrivateDormOwner: unknown private room");
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::UnknownPrivateRoom),
        });
    }
    let Some(char_inst_id) = char_inst_id else {
        tracing::warn!(slot = slot_id, "setPrivateDormOwner: missing charInstId");
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::MissingCharInst),
        });
    };
    if char_inst_id <= 0 && char_inst_id != EMPTY_CHAR_INST {
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::InvalidCharInst),
        });
    }
    let new_key = char_inst_id.to_string();
    if char_inst_id > 0
        && (state.get(&["troop", "chars", new_key.as_str()]).is_none()
            || state
                .get(&["building", "chars", new_key.as_str()])
                .is_none())
    {
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::UnknownCharInst),
        });
    }

    let mut changed = false;

    // ① 清理旧 owner：从该宿舍 owner 位置移除，并同步其 chars[].privateRooms。
    let old_owners = int_list(
        private
            .get(slot_id)
            .and_then(|room| room.get("owners"))
            .cloned(),
    );
    for old_id in old_owners {
        if old_id <= 0 || old_id == char_inst_id {
            continue;
        }
        let key = old_id.to_string();
        let rooms = string_list(state.get(&["building", "chars", key.as_str(), "privateRooms"]));
        if !rooms.iter().any(|room| room == slot_id) {
            continue;
        }
        let next: Vec<String> = rooms.into_iter().filter(|room| room != slot_id).collect();
        if state.set_value(
            &["building", "chars", key.as_str(), "privateRooms"],
            string_values(&next),
        )? {
            changed = true;
        }
    }

    // ②③ 同步新 owner：先退出其它私人宿舍，再把本宿舍追加到 privateRooms 末尾。
    if state
        .get(&["building", "chars", new_key.as_str()])
        .is_some()
    {
        let current =
            string_list(state.get(&["building", "chars", new_key.as_str(), "privateRooms"]));
        for other_slot in &current {
            if other_slot == slot_id {
                continue;
            }
            let mut owners = int_list(state.get(&[
                "building",
                "rooms",
                PRIVATE_ROOMS,
                other_slot.as_str(),
                "owners",
            ]));
            let before = owners.clone();
            owners.retain(|id| *id != char_inst_id);
            if owners != before {
                if state.set_value(
                    &[
                        "building",
                        "rooms",
                        PRIVATE_ROOMS,
                        other_slot.as_str(),
                        "owners",
                    ],
                    int_values(&owners),
                )? {
                    changed = true;
                }
            }
        }
        // 一干员最多一个私人宿舍：privateRooms 只保留本宿舍（参考实现只把 slotId 挪到末尾、
        // 保留其它槽位，留下「房间 owners 已清空但 privateRooms 仍挂着」的不一致，见模块文档）。
        let next = vec![slot_id.to_string()];
        if next != current {
            if state.set_value(
                &["building", "chars", new_key.as_str(), "privateRooms"],
                string_values(&next),
            )? {
                changed = true;
            }
        }
    }

    // ④ 正常选择写入单名 owner；客户端清空哨兵映射为空 owners，不把 -1 当成干员存档。
    let next_owners = if char_inst_id == EMPTY_CHAR_INST {
        Vec::new()
    } else {
        vec![char_inst_id]
    };
    let current_owners = int_list(
        private
            .get(slot_id)
            .and_then(|room| room.get("owners"))
            .cloned(),
    );
    if current_owners != next_owners {
        if state.set_value(
            &["building", "rooms", PRIVATE_ROOMS, slot_id, "owners"],
            int_values(&next_owners),
        )? {
            changed = true;
        }
    }

    Ok(SetDormOwnerOutcome {
        changed,
        reject: None,
    })
}
