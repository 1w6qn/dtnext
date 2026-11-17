//! 住宿管理切片：/building/setPrivateDormOwner（私人宿舍归属）+ /building/cleanRoomSlot（清空房间槽位）。
//!
//! setPrivateDormOwner（参考实现 app/game/modules/building/logic/chars.ts 的 setPrivateDormOwner）：
//! - 客户端 CS 字段是 `charInsId`（大 S），历史私服读 `charInstId` 导致 `owners:[null]` 破坏存档；
//!   本端两种拼写都接受（`charInstId` 优先，与参考实现一致）；
//! - 请求缺 charInstId/charInsId → 不写状态、返回 MissingCharInst（参考实现静默 return）；
//! - `building.rooms.PRIVATE[slotId]` 不存在 → 不写状态、返回 UnknownPrivateRoom（参考实现静默 return）；
//! - 流程：① 旧 owners 里 >0 且 != 新 id 的干员，从其 `building.chars[id].privateRooms` 移除
//!   slotId；② 新 owner 若已在其它私人宿舍，从那些 `PRIVATE[otherSlot].owners` 移除该 id；
//!   ③ `privateRooms = [slotId]`（一干员一私人宿舍）；④ `room.owners = [charInstId]`；
//! - 正数 owner 必须同时存在于 `troop.chars` 与 `building.chars`，在任何旧归属变更前校验；
//!   客户端未选择干员时发送 -1（BuildingPrivateSelectIndexState.OverrideSelectConfirmed），
//!   该哨兵清空 owners，其它非正数与未知干员均拒绝。
//!
//! cleanRoomSlot（参考实现同文件的 cleanRoomSlot）：
//! - `building.roomSlots[roomSlotId].charInstIds` 全置 -1，其它字段不动；
//! - `roomSlotId` 不存在 → 不写状态、返回 UnknownRoomSlot（参考实现静默 no-op）。
//!
//! 与参考实现的偏离（都记在这里而不是埋在代码里）：
//! - 清空槽位后立即调用 `recompute_char_scales` 重算心情档位。参考实现不重算（等客户端下一次
//!   sync），但本项目的 `changeScale` 是服务端权威字段，且 assignChar/batchRestChar 同样在
//!   写入口重算，这里保持一致。
//! - 不维护 `building.chars[].roomSlotId`（参考实现同样不维护，保持 bug 兼容，见 room.rs 文档）。
//! - 同值写入不算 changed（不产生 delta），参考实现无条件赋值。
//! - ③ 只保留 `[slotId]`，同时删掉新 owner 在其它私人宿舍的 `privateRooms` 残留。参考实现把
//!   slotId 挪到末尾、保留其它槽位（`filter(≠slotId) + [slotId]`），会在「房间 owners 已清空」
//!   后仍让干员挂着旧宿舍，与它自己注释里的「一干员一私人宿舍」不一致；这里按该不变量收敛。

use dtnext_data::Package;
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

/// cleanRoomSlot 的业务拒绝。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanRoomReject {
    /// 房间槽位不存在（客户端持有过期布局）。
    UnknownRoomSlot,
    /// 槽位没有 charInstIds 字段（存档损坏）；参考实现会抛异常，这里 no-op。
    MissingCharInstIds,
}

/// 一次清空房间槽位的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanRoomOutcome {
    /// 是否真的改了状态（同值写入为 false，不产生 delta）。
    pub changed: bool,
    /// 业务拒绝原因；Some 时 changed 必为 false。
    pub reject: Option<CleanRoomReject>,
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

/// /building/setPrivateDormOwner：设置私人宿舍归属（一干员最多一个私人宿舍）。
pub fn set_private_dorm_owner(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: Option<i64>,
) -> Result<SetDormOwnerOutcome, RuleError> {
    set_private_dorm_owner_inner(state, slot_id, char_inst_id, true)
}

/// 只供无 version=2 的历史 WAL 重放：恢复旧日志已写入的未知 owner / -1 数组。
/// 历史日志全部检查点化且旧段不再保留后移除，正常请求不可调用。
pub fn set_private_dorm_owner_legacy(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: Option<i64>,
) -> Result<SetDormOwnerOutcome, RuleError> {
    set_private_dorm_owner_inner(state, slot_id, char_inst_id, false)
}

fn set_private_dorm_owner_inner(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: Option<i64>,
    strict: bool,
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
    if strict && char_inst_id <= 0 && char_inst_id != EMPTY_CHAR_INST {
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::InvalidCharInst),
        });
    }
    let new_key = char_inst_id.to_string();
    if strict
        && char_inst_id > 0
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
    let next_owners = if strict && char_inst_id == EMPTY_CHAR_INST {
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

/// /building/cleanRoomSlot：清空房间槽位的干员列表（全部置 -1）。
pub fn clean_room_slot(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
) -> Result<CleanRoomOutcome, RuleError> {
    let Some(slot) = state.get(&["building", "roomSlots", room_slot_id]) else {
        tracing::warn!(slot = room_slot_id, "cleanRoomSlot: unknown room slot");
        return Ok(CleanRoomOutcome {
            changed: false,
            reject: Some(CleanRoomReject::UnknownRoomSlot),
        });
    };
    let Some(ids) = slot.get("charInstIds").and_then(Value::as_array).cloned() else {
        tracing::warn!(
            slot = room_slot_id,
            "cleanRoomSlot: slot has no charInstIds"
        );
        return Ok(CleanRoomOutcome {
            changed: false,
            reject: Some(CleanRoomReject::MissingCharInstIds),
        });
    };
    let cleaned = vec![EMPTY_CHAR_INST; ids.len()];
    let would_change = ids.iter().any(|id| id.as_i64() != Some(EMPTY_CHAR_INST));
    if would_change {
        // 清岗会改变生产/训练速度；先按旧速度推进到请求时刻。
        crate::accrue::accrue_building_outputs_to(state, package, now)?;
    }
    let changed = state.set_value(
        &["building", "roomSlots", room_slot_id, "charInstIds"],
        int_values(&cleaned),
    )?;
    if changed {
        // 与 assignChar/batchRestChar 一致：写入口立即重算心情档位。
        crate::mood::recompute_char_scales_at(state, package, now)?;
    }
    Ok(CleanRoomOutcome {
        changed,
        reject: None,
    })
}
