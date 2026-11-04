//! 房间建造与生命周期切片：/building/buildRoom（建造房间 = 占一个槽位、扣成本、起建造计时）
//! 与 /building/upgradeRoom、/building/completeUpgradeRoom、/building/degradeRoom（升级/完成/降级）。
//!
//! 参考实现 D:/develop/DoctorateTs/app/game/modules/building/logic/construction.ts:138-174
//! （buildRoom）与 :176-194（_canAfford）、:245-272（_roomUnlockSatisfied）、
//! :310-317（_powerBalance）、:402-417（_applyBuildCost）：
//!
//! 1. 未知槽位 → 不写状态（no-op）；
//! 2. 房间类型未知（building_data.Rooms 无该 roomId）→ no-op；
//! 3. 解锁条件不满足（phase.UnlockCondId -> roomUnlockConds[condId].Number[*]）→ no-op；
//! 4. 成本不足（items：GOLD 比 status.gold，其余比 inventory；labor 比劳动力）→ no-op；
//! 5. 电力不足（当前余额 - 原房间耗电 + 新房间耗电 < 0）→ no-op；
//! 6. 通过后扣成本、slot.state=1（建造中；completeUpgradeRoom 完成后才置 2）、
//!    slot.roomId/slot.level=1、记录 building.maxLevelReached（曾达等级）、
//!    slot.completeConstructTime = now + max(1, buildCost.time)，并确保
//!    building.rooms[roomId][roomSlotId] 存在（客户端按房间类型查房间对象）。
//!
//! 本切片的**偏离**（记录在案）：
//! - 参考实现在末尾 emit HasRoom 任务事件；本项目没有任务系统，只把房间数记进日志；
//! - 旧房间类型在 building.rooms[oldRoomId] 下的条目不清除（参考实现同样不清除，
//!   保持 bug 兼容）；building.chars[].roomSlotId 也不维护（同参考）；
//! - 不校验 building_data.Rooms[roomId].MaxCount（参考实现也没有）与 CanLevelDown
//!   （那是降级端点的事）。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// 房间与解锁条件的所在表（内容包 manifest 的字段名）。
pub const BUILDING_TABLE: &str = "building_data";
/// Rooms 容器（按 roomId 取记录）。
pub const ROOMS_CONTAINER: &str = "Rooms";
/// RoomUnlockConds 容器（按 condId 取记录）。
pub const ROOM_UNLOCK_CONDS_CONTAINER: &str = "RoomUnlockConds";
/// ItemType 枚举里 GOLD 的序号（Torappu.ItemType）。
pub const ITEM_TYPE_GOLD: i64 = 4;
/// RoomType 位标志：FUNCTIONAL（「功能房间数」条件，不含电梯/走廊）。
pub const ROOM_TYPE_FUNCTIONAL: i64 = 3710;
/// 电梯的房间类型名（FUNCTIONAL 条件里排除）。
pub const ELEVATOR_ROOM: &str = "ELEVATOR";
/// 走廊的房间类型名。
pub const CORRIDOR_ROOM: &str = "CORRIDOR";

/// Torappu.BuildingData.RoomType 是位标志而非枚举序号
/// （CONTROL=1 / POWER=2 / MANUFACTURE=4 / SHOP=8 / DORMITORY=16 / MEETING=32 /
/// HIRE=64 / ELEVATOR=128 / CORRIDOR=256 / TRADING=512 / WORKSHOP=1024 /
/// TRAINING=2048 / PRIVATE=4096 / RECYCLE=8192 / FUNCTIONAL=3710 / ALL=8191）。
pub fn room_type_flag(room_id: &str) -> Option<i64> {
    Some(match room_id {
        "NONE" => 0,
        "CONTROL" => 1,
        "POWER" => 2,
        "MANUFACTURE" => 4,
        "SHOP" => 8,
        "DORMITORY" => 16,
        "MEETING" => 32,
        "HIRE" => 64,
        "ELEVATOR" => 128,
        "CORRIDOR" => 256,
        "TRADING" => 512,
        "WORKSHOP" => 1024,
        "TRAINING" => 2048,
        "PRIVATE" => 4096,
        "RECYCLE" => 8192,
        "FUNCTIONAL" => ROOM_TYPE_FUNCTIONAL,
        "ALL" => 8191,
        _ => return None,
    })
}

/// 建造/升级成本里的一项（对齐 ItemBundle：id + 数量 + ItemType）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildCostItem {
    pub id: String,
    /// ItemType 序号；GOLD 是 4。
    pub ty: i64,
    pub count: i64,
}

/// 一个相位（等级）的建造成本（buildCost：items + time + labor）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildCost {
    pub items: Vec<BuildCostItem>,
    /// 建造耗时（秒）；官方数据常为 0，此时按 1 秒计时。
    pub time: i64,
    /// 劳动力消耗。
    pub labor: i64,
}

/// 房间某一级的相位数据（本切片只用到电量/解锁条件/建造成本）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomPhase {
    /// 相位电量：POWER 为正（发电），其余为负（耗电）。
    pub electricity: i64,
    /// 解锁条件 id（如 MANUFACTURE#1）；空表示无前置。
    pub unlock_cond_id: String,
    pub build_cost: BuildCost,
}

/// 读某个房间类型某一级的相位（building_data.Rooms[roomId].Phases[level-1]）。
///
/// 房间/等级缺失返回 None（调用方按「未知房间」拒绝）。
pub fn room_phase(package: &Package, room_id: &str, level: i64) -> Option<RoomPhase> {
    if level < 1 {
        return None;
    }
    let room = package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id)?;
    let phases = room.list("Phases")?;
    let phase = phases.table((level - 1) as usize)?;
    let build_cost = match phase.table("BuildCost") {
        Some(cost) => {
            let mut items = Vec::new();
            if let Some(list) = cost.list("Items") {
                for index in 0..list.len() {
                    let Some(item) = list.table(index) else {
                        continue;
                    };
                    items.push(BuildCostItem {
                        id: item.str("Id").unwrap_or_default().to_string(),
                        ty: item.i64("Type").unwrap_or(0),
                        count: item.i64("Count").unwrap_or(0),
                    });
                }
            }
            BuildCost {
                items,
                time: cost.i64("Time").unwrap_or(0),
                labor: cost.i64("Labor").unwrap_or(0),
            }
        }
        None => BuildCost::default(),
    };
    Some(RoomPhase {
        electricity: phase.i64("Electricity").unwrap_or(0),
        unlock_cond_id: phase.str("UnlockCondId").unwrap_or_default().to_string(),
        build_cost,
    })
}

/// 建造被拒绝的原因（业务拒绝：HTTP 200 + 空 delta，不写状态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildReject {
    /// 房间槽位不存在（客户端持有过期布局）。
    UnknownRoomSlot,
    /// 房间类型未知（内容包无该 roomId，或没有内容包）。
    UnknownRoom,
    /// 解锁条件不满足（如制造站需要发电站达到某等级）。
    UnlockUnsatisfied { cond_id: String },
    /// 成本不足（物品/金币/劳动力）。
    CannotAfford { id: String, need: i64, have: i64 },
    /// 电力余额不足（建后为负）。
    PowerShortage {
        balance: i64,
        old_electricity: i64,
        new_electricity: i64,
    },
}

/// 一次建造的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRoomOutcome {
    /// 是否真的改了状态。
    pub built: bool,
    /// 业务拒绝原因；Some 时 built 必为 false。
    pub reject: Option<BuildReject>,
    /// 建造后已占用（roomId 非空）的槽位数——参考实现用它推进 HasRoom 任务。
    pub room_count: i64,
}

/// 建造房间（对齐参考实现 buildRoom）。
///
/// package 为 None（没有内容包）时按「未知房间」拒绝——没有相位数据就无法扣成本。
pub fn build_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    room_id: &str,
    now: i64,
) -> Result<BuildRoomOutcome, RuleError> {
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "buildRoom: unknown room slot");
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnknownRoomSlot),
            room_count: occupied_count(&slots),
        });
    };
    let old_room_id = slot
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let old_level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
    let room_count_before = occupied_count(&slots);

    let Some(package) = package else {
        tracing::warn!(room = room_id, "buildRoom: no content package, rejecting");
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnknownRoom),
            room_count: room_count_before,
        });
    };
    let Some(phase) = room_phase(package, room_id, 1) else {
        tracing::warn!(room = room_id, "buildRoom: unknown room type");
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnknownRoom),
            room_count: room_count_before,
        });
    };

    if !unlock_satisfied(&slots, package, &phase.unlock_cond_id) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            cond = %phase.unlock_cond_id,
            "buildRoom: unlock condition not satisfied"
        );
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnlockUnsatisfied {
                cond_id: phase.unlock_cond_id.clone(),
            }),
            room_count: room_count_before,
        });
    }

    if let Some(reject) = can_afford(state, &phase.build_cost) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            reject = ?reject,
            "buildRoom: cannot afford"
        );
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(reject),
            room_count: room_count_before,
        });
    }

    let old_electricity = if old_room_id.is_empty() {
        0
    } else {
        room_phase(package, &old_room_id, old_level)
            .map(|old| old.electricity)
            .unwrap_or(0)
    };
    let new_electricity = phase.electricity;
    let balance = power_balance(&slots, package);
    if balance - old_electricity + new_electricity < 0 {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            balance,
            old_electricity,
            new_electricity,
            "buildRoom: power shortage"
        );
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::PowerShortage {
                balance,
                old_electricity,
                new_electricity,
            }),
            room_count: room_count_before,
        });
    }

    apply_cost(state, &phase.build_cost)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    state.set_value(
        &["building", "roomSlots", room_slot_id, "roomId"],
        Value::String(room_id.to_string()),
    )?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], 1)?;
    let timer = now.saturating_add(phase.build_cost.time.max(1));
    state.set_i64(
        &["building", "roomSlots", room_slot_id, "completeConstructTime"],
        timer,
    )?;
    touch_max_level(state, room_id, 1)?;
    ensure_room_object(state, room_id, room_slot_id)?;

    let room_count = room_count_before + i64::from(old_room_id.is_empty());
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        timer,
        room_count,
        "buildRoom: built"
    );
    Ok(BuildRoomOutcome {
        built: true,
        reject: None,
        room_count,
    })
}

/// 当前 roomSlots（48 项，值很小；快照后逐个单路径写入）。
fn slots(state: &mut PlayerState) -> serde_json::Map<String, Value> {
    state
        .get(&["building", "roomSlots"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn occupied_count(slots: &serde_json::Map<String, Value>) -> i64 {
    slots
        .values()
        .filter(|slot| {
            slot.get("roomId")
                .and_then(Value::as_str)
                .is_some_and(|room_id| !room_id.is_empty())
        })
        .count() as i64
}

/// 电力余额 = 所有已建房间按「当前相位电量」求和（POWER 正、其余负）。
fn power_balance(slots: &serde_json::Map<String, Value>, package: &Package) -> i64 {
    let mut balance = 0;
    for slot in slots.values() {
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        if room_id.is_empty() {
            continue;
        }
        let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        balance += room_phase(package, room_id, level.max(1))
            .map(|phase| phase.electricity)
            .unwrap_or(0);
    }
    balance
}

/// 达到某等级的指定类型房间数（ty 是 RoomType 位标志，可与 room_type_flag 相与）。
fn count_of_type(slots: &serde_json::Map<String, Value>, ty: i64, need_level: i64) -> i64 {
    let mut count = 0;
    for slot in slots.values() {
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        if room_id.is_empty() {
            continue;
        }
        let Some(flag) = room_type_flag(room_id) else {
            continue;
        };
        if flag & ty == 0 {
            continue;
        }
        let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        if level >= need_level {
            count += 1;
        }
    }
    count
}

/// 解锁条件判定：roomUnlockConds[condId].Number[*] = { Type(位标志), Level, Count }。
///
/// 每项独立判定：类型命中（room_type_flag & Type != 0）且等级 >= Level 的房间数 >= Count。
/// Type 是 RoomType 位标志而非枚举序号（CONTROL#2 实测 11902 = 多类组合）；FUNCTIONAL=3710
/// 天然排除中枢/电梯/走廊/私室/回收间，因此不再单独特判。
fn unlock_satisfied(
    slots: &serde_json::Map<String, Value>,
    package: &Package,
    cond_id: &str,
) -> bool {
    if cond_id.is_empty() {
        return true;
    }
    let Some(cond) = package.record(BUILDING_TABLE, ROOM_UNLOCK_CONDS_CONTAINER, cond_id) else {
        return true;
    };
    let Some(numbers) = cond.list("Number") else {
        return true;
    };
    for index in 0..numbers.len() {
        let Some(entry) = numbers.table(index) else {
            continue;
        };
        let Some(item) = entry.table("Value") else {
            continue;
        };
        let ty = item.i64("Type").unwrap_or(0);
        let need_level = item.i64("Level").unwrap_or(0);
        let need_count = item.i64("Count").unwrap_or(0);
        // Type 是 RoomType 位标志（官方数据里会出现多类组合，如 CONTROL#2 的 11902）：
        // 语义是"达到 need_level 的、类型命中的房间数 >= need_count"。
        // FUNCTIONAL(3710) 天然排除中枢/电梯/走廊/私室/回收间，无需特判。
        if count_of_type(slots, ty, need_level) < need_count {
            return false;
        }
    }
    true
}

/// 成本足额校验（物品/金币/劳动力）。返回 Some(reject) 表示不足。
fn can_afford(state: &mut PlayerState, cost: &BuildCost) -> Option<BuildReject> {
    for item in &cost.items {
        if item.count <= 0 {
            continue;
        }
        let have = if item.ty == ITEM_TYPE_GOLD {
            state.get_i64(&["status", "gold"]).unwrap_or(0)
        } else {
            state.inventory_count(&item.id)
        };
        if have < item.count {
            return Some(BuildReject::CannotAfford {
                id: item.id.clone(),
                need: item.count,
                have,
            });
        }
    }
    if cost.labor > 0 {
        let labor = state
            .get_i64(&["building", "status", "labor", "value"])
            .unwrap_or(0);
        if labor < cost.labor {
            return Some(BuildReject::CannotAfford {
                id: "labor".to_string(),
                need: cost.labor,
                have: labor,
            });
        }
    }
    None
}

/// 扣减成本：金币走 status.gold，其余走 inventory；劳动力按 max(0, value - labor)。
fn apply_cost(state: &mut PlayerState, cost: &BuildCost) -> Result<(), RuleError> {
    for item in &cost.items {
        if item.count <= 0 {
            continue;
        }
        if item.ty == ITEM_TYPE_GOLD {
            let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
            state.set_i64(&["status", "gold"], gold - item.count)?;
        } else {
            state.inventory_add(&item.id, -item.count)?;
        }
    }
    if cost.labor > 0 {
        let labor = state
            .get_i64(&["building", "status", "labor", "value"])
            .unwrap_or(0);
        state.set_i64(
            &["building", "status", "labor", "value"],
            (labor - cost.labor).max(0),
        )?;
    }
    Ok(())
}

/// 维护 building.maxLevelReached[roomId]（曾达等级，降级不回退；旧存档惰性创建）。
fn touch_max_level(state: &mut PlayerState, room_id: &str, level: i64) -> Result<(), RuleError> {
    let current = state
        .get(&["building", "maxLevelReached", room_id])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    if current < level {
        state.set_i64(&["building", "maxLevelReached", room_id], level)?;
    }
    Ok(())
}

/// 确保 building.rooms[roomId][roomSlotId] 存在（客户端按房间类型查房间对象）。
///
/// 参考实现只在 rooms[roomId] 容器已存在时补条目（缺容器时跳过），这里保持一致。
fn ensure_room_object(
    state: &mut PlayerState,
    room_id: &str,
    room_slot_id: &str,
) -> Result<(), RuleError> {
    let exists = state
        .get(&["building", "rooms", room_id])
        .and_then(|value| value.as_object().map(|rooms| rooms.contains_key(room_slot_id)))
        .unwrap_or(false);
    if exists {
        return Ok(());
    }
    // 逐字段写（set_value 的 Object 会按不透明 Raw 落盘，之后就读不进子树了）。
    state.set_i64(&["building", "rooms", room_id, room_slot_id, "state"], 1)?;
    Ok(())
}


// ===== 房间生命周期：升级 / 完成 / 降级 =====
//
// 参考实现 D:/develop/DoctorateTs/app/game/modules/building/logic/construction.ts:327-353
// （upgradeRoom）、:362-372（completeUpgradeRoom）、:382-399（degradeRoom）。

/// 房间最大等级（building_data.Rooms[roomId].Phases 长度；未知房间/无内容包返回 0）。
pub fn room_max_level(package: &Package, room_id: &str) -> i64 {
    let Some(room) = package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id) else {
        return 0;
    };
    room.list("Phases")
        .map(|phases| phases.len() as i64)
        .unwrap_or(0)
}

/// 房间是否允许降级（building_data.Rooms[roomId].CanLevelDown）。
///
/// FlatBuffers 省略默认值：字段缺失 = false（官方数据里 CONTROL/WORKSHOP/HIRE/MEETING/
/// TRAINING 不可降级），只有房间记录本身不存在时才按 true 容错。
pub fn room_can_level_down(package: &Package, room_id: &str) -> bool {
    match package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id) {
        Some(room) => room.bool("CanLevelDown").unwrap_or(false),
        None => true,
    }
}

/// 升级被拒绝的原因（业务拒绝：HTTP 200 + 空 delta，不写状态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradeReject {
    /// 房间槽位不存在。
    UnknownRoomSlot,
    /// 槽位还没有房间（roomId 为空）。
    NoRoom,
    /// 没有升级空间（目标等级钳制后 <= 当前等级）。
    AlreadyMaxLevel { level: i64 },
    /// 目标等级的相位不存在（没有内容包 / 房间类型未知）。
    UnknownPhase { target: i64 },
    /// 解锁条件不满足（如制造站 L2/L3 需要中枢等级）。
    UnlockUnsatisfied { cond_id: String },
    /// 成本不足。
    CannotAfford { id: String, need: i64, have: i64 },
    /// 电力余额不足（升级后为负）。
    PowerShortage {
        balance: i64,
        old_electricity: i64,
        new_electricity: i64,
    },
}

/// 一次升级的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeOutcome {
    /// 是否真的改了状态。
    pub upgraded: bool,
    pub reject: Option<UpgradeReject>,
    /// 请求后的实际等级（被拒绝时为当前等级）。
    pub level: i64,
}

/// 升级房间等级（对齐参考实现 upgradeRoom）。
///
/// 目标等级先钳制到 [1, roomMaxLevel]；没有升级空间时 no-op。通过后扣成本、
/// slot.level=目标等级、slot.state=1（升级中，complete_upgrade_room 置 2）、
/// 维护 building.maxLevelReached。参考实现**不**改写 completeConstructTime，
/// 因此紧接着的 completeUpgradeRoom 会立即把它置为已完成（保持 bug 兼容）。
pub fn upgrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    target_level: i64,
) -> Result<UpgradeOutcome, RuleError> {
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "upgradeRoom: unknown room slot");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnknownRoomSlot),
            level: 0,
        });
    };
    let room_id = slot
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let current_level = slot
        .get("level")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    if room_id.is_empty() {
        tracing::warn!(slot = room_slot_id, "upgradeRoom: slot has no room");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::NoRoom),
            level: current_level,
        });
    }
    let Some(package) = package else {
        tracing::warn!(room = room_id, "upgradeRoom: no content package, rejecting");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnknownPhase {
                target: target_level.max(1),
            }),
            level: current_level,
        });
    };
    let max_level = room_max_level(package, &room_id).max(1);
    let target = target_level.max(1).min(max_level);
    if target <= current_level {
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::AlreadyMaxLevel {
                level: current_level,
            }),
            level: current_level,
        });
    }
    let Some(phase) = room_phase(package, &room_id, target) else {
        tracing::warn!(room = room_id, target, "upgradeRoom: unknown phase");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnknownPhase { target }),
            level: current_level,
        });
    };
    if !unlock_satisfied(&slots, package, &phase.unlock_cond_id) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            target,
            cond = %phase.unlock_cond_id,
            "upgradeRoom: unlock condition not satisfied"
        );
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnlockUnsatisfied {
                cond_id: phase.unlock_cond_id.clone(),
            }),
            level: current_level,
        });
    }
    if let Some(reject) = can_afford(state, &phase.build_cost) {
        let BuildReject::CannotAfford { id, need, have } = reject else {
            return Err(RuleError::internal("upgradeRoom: unexpected reject kind"));
        };
        tracing::warn!(slot = room_slot_id, room = room_id, id = %id, need, have, "upgradeRoom: cannot afford");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::CannotAfford { id, need, have }),
            level: current_level,
        });
    }
    let old_electricity = room_phase(package, &room_id, current_level)
        .map(|old| old.electricity)
        .unwrap_or(0);
    let new_electricity = phase.electricity;
    let balance = power_balance(&slots, package);
    if balance - old_electricity + new_electricity < 0 {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            balance,
            old_electricity,
            new_electricity,
            "upgradeRoom: power shortage"
        );
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::PowerShortage {
                balance,
                old_electricity,
                new_electricity,
            }),
            level: current_level,
        });
    }

    apply_cost(state, &phase.build_cost)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    touch_max_level(state, &room_id, target)?;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        from = current_level,
        to = target,
        "upgradeRoom: upgraded"
    );
    Ok(UpgradeOutcome {
        upgraded: true,
        reject: None,
        level: target,
    })
}

/// 完成建造/升级的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteOutcome {
    /// 被置为 state=2 的槽位（按槽位名排序，便于日志/断言）。
    pub completed: Vec<String>,
    /// 写入 event.building 的下一个重置边界。
    pub event_building: i64,
}

/// 完成房间建造/升级（对齐参考实现 completeUpgradeRoom）。
///
/// 扫描全部 roomSlots：state==1 且 completeConstructTime <= now 的槽位置 state=2；
/// 无论是否完成，都把 event.building 刷新到下一个 04:00/16:00 边界。
pub fn complete_upgrade_room(
    state: &mut PlayerState,
    now: i64,
) -> Result<CompleteOutcome, RuleError> {
    let slots = slots(state);
    let mut completed = Vec::new();
    for (slot_id, slot) in &slots {
        let slot_state = slot.get("state").and_then(Value::as_i64).unwrap_or(0);
        let Some(finish) = slot.get("completeConstructTime").and_then(Value::as_i64) else {
            continue;
        };
        if slot_state == 1 && finish <= now {
            completed.push(slot_id.clone());
        }
    }
    completed.sort();
    for slot_id in &completed {
        state.set_i64(&["building", "roomSlots", slot_id, "state"], 2)?;
    }
    let event_building = crate::reset::next_daily_boundary(now);
    state.set_i64(&["event", "building"], event_building)?;
    tracing::info!(
        completed = completed.len(),
        event_building,
        "completeUpgradeRoom: done"
    );
    Ok(CompleteOutcome {
        completed,
        event_building,
    })
}

/// 降级被拒绝的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DegradeReject {
    UnknownRoomSlot,
    NoRoom,
    /// 已经是最低等级（1 级）。
    AtMinLevel,
    /// 该房间类型不可降级（CanLevelDown=false：控制中枢/加工站/办公室/训练室/会客室）。
    NotDegradable,
    /// 降级会减少供电导致电力余额为负（只对发电站这类正电量房间检查）。
    PowerShortage {
        balance: i64,
        old_electricity: i64,
        new_electricity: i64,
    },
}

/// 一次降级的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DegradeOutcome {
    pub degraded: bool,
    pub reject: Option<DegradeReject>,
    /// 降级后的等级（被拒绝时为当前等级）。
    pub level: i64,
}

/// 降级房间等级（对齐参考实现 degradeRoom）。
///
/// 简化实现：不返还建造材料（参考实现同样不返还，客户端响应的 payback 恒缺省）；
/// 降级后 state=2（已完成）。
pub fn degrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
) -> Result<DegradeOutcome, RuleError> {
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "degradeRoom: unknown room slot");
        return Ok(DegradeOutcome {
            degraded: false,
            reject: Some(DegradeReject::UnknownRoomSlot),
            level: 0,
        });
    };
    let room_id = slot
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let level = slot
        .get("level")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    if room_id.is_empty() {
        return Ok(DegradeOutcome {
            degraded: false,
            reject: Some(DegradeReject::NoRoom),
            level,
        });
    }
    if level <= 1 {
        return Ok(DegradeOutcome {
            degraded: false,
            reject: Some(DegradeReject::AtMinLevel),
            level,
        });
    }
    if let Some(package) = package {
        if !room_can_level_down(package, &room_id) {
            tracing::warn!(slot = room_slot_id, room = room_id, "degradeRoom: not degradable");
            return Ok(DegradeOutcome {
                degraded: false,
                reject: Some(DegradeReject::NotDegradable),
                level,
            });
        }
        let target = (level - 1).max(1);
        let old_electricity = room_phase(package, &room_id, level)
            .map(|phase| phase.electricity)
            .unwrap_or(0);
        let new_electricity = room_phase(package, &room_id, target)
            .map(|phase| phase.electricity)
            .unwrap_or(0);
        // 只有"降级会减少供电"时才要求余额不为负（耗电房间降级只会省电）。
        if new_electricity < old_electricity {
            let balance = power_balance(&slots, package);
            if balance - old_electricity + new_electricity < 0 {
                tracing::warn!(
                    slot = room_slot_id,
                    room = room_id,
                    balance,
                    old_electricity,
                    new_electricity,
                    "degradeRoom: power shortage"
                );
                return Ok(DegradeOutcome {
                    degraded: false,
                    reject: Some(DegradeReject::PowerShortage {
                        balance,
                        old_electricity,
                        new_electricity,
                    }),
                    level,
                });
            }
        }
    }
    let target = (level - 1).max(1);
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 2)?;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        from = level,
        to = target,
        "degradeRoom: degraded"
    );
    Ok(DegradeOutcome {
        degraded: true,
        reject: None,
        level: target,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtnext_state::PlayerState;

    const TS: i64 = 1_760_000_000;
    const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
    const SAVE_BASE: &str = r#"{"status":{"gold":100},"inventory":{"3131":5},"building":{"status":{"labor":{"buffSpeed":0,"processPoint":0,"value":225,"maxValue":225,"lastUpdateTime":0}},"chars":{},"roomSlots":{"slot_1":{"roomId":"","level":0,"state":0,"charInstIds":[],"completeConstructTime":-1},"slot_2":{"roomId":"CORRIDOR","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1},"slot_3":{"roomId":"POWER","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1},"slot_4":{"roomId":"CONTROL","level":3,"state":2,"charInstIds":[],"completeConstructTime":-1}},"rooms":{"POWER":{"slot_3":{"state":2}},"CONTROL":{"slot_4":{"state":2}},"DORMITORY":{},"MANUFACTURE":{}},"furniture":{}}}"#;
    const SAVE_BROKE: &str = r#"{"status":{"gold":100},"inventory":{"3131":0},"building":{"status":{"labor":{"buffSpeed":0,"processPoint":0,"value":225,"maxValue":225,"lastUpdateTime":0}},"chars":{},"roomSlots":{"slot_1":{"roomId":"","level":0,"state":0,"charInstIds":[],"completeConstructTime":-1},"slot_2":{"roomId":"CORRIDOR","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1},"slot_3":{"roomId":"POWER","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1},"slot_4":{"roomId":"CONTROL","level":3,"state":2,"charInstIds":[],"completeConstructTime":-1}},"rooms":{"POWER":{"slot_3":{"state":2}},"CONTROL":{"slot_4":{"state":2}},"DORMITORY":{},"MANUFACTURE":{}},"furniture":{}}}"#;
    const SAVE_NO_POWER: &str = r#"{"status":{"gold":100},"inventory":{"3131":5},"building":{"status":{"labor":{"buffSpeed":0,"processPoint":0,"value":225,"maxValue":225,"lastUpdateTime":0}},"chars":{},"roomSlots":{"slot_1":{"roomId":"","level":0,"state":0,"charInstIds":[],"completeConstructTime":-1},"slot_2":{"roomId":"CORRIDOR","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1},"slot_4":{"roomId":"CONTROL","level":3,"state":2,"charInstIds":[],"completeConstructTime":-1}},"rooms":{"CONTROL":{"slot_4":{"state":2}},"DORMITORY":{},"MANUFACTURE":{}},"furniture":{}}}"#;
    const SAVE_NO_CONTROL: &str = r#"{"status":{"gold":100},"inventory":{"3131":5},"building":{"status":{"labor":{"buffSpeed":0,"processPoint":0,"value":225,"maxValue":225,"lastUpdateTime":0}},"chars":{},"roomSlots":{"slot_1":{"roomId":"","level":0,"state":0,"charInstIds":[],"completeConstructTime":-1},"slot_2":{"roomId":"CORRIDOR","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1},"slot_3":{"roomId":"POWER","level":1,"state":2,"charInstIds":[],"completeConstructTime":-1}},"rooms":{"POWER":{"slot_3":{"state":2}},"DORMITORY":{},"MANUFACTURE":{}},"furniture":{}}}"#;

    fn package() -> Option<Package> {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/pkg")
            .join(PKG_HASH);
        if !dir.join("manifest.json").is_file() {
            eprintln!("skip: package not found {}", dir.display());
            return None;
        }
        Some(Package::open(dir).expect("open package"))
    }

    fn state(save: &str) -> PlayerState {
        PlayerState::from_save_str(save).expect("parse synthetic save")
    }

    fn delta(state: &mut PlayerState) -> serde_json::Value {
        let text = state.take_delta_json().unwrap_or_else(|| "{}".to_string());
        serde_json::from_str(&text).expect("delta json")
    }

    #[test]
    fn room_type_flags_are_bit_flags_not_enum_ordinals() {
        assert_eq!(room_type_flag("POWER"), Some(2));
        assert_eq!(room_type_flag("MANUFACTURE"), Some(4));
        assert_eq!(room_type_flag("FUNCTIONAL"), Some(3710));
        assert_eq!(room_type_flag("SHOP"), Some(8));
        assert_eq!(room_type_flag("UNKNOWN_ROOM"), None);
    }

    #[test]
    fn room_phase_reads_real_content_package() {
        let Some(package) = package() else {
            return;
        };
        let phase = room_phase(&package, "MANUFACTURE", 1).expect("phase");
        assert_eq!(phase.electricity, -10);
        assert_eq!(phase.unlock_cond_id, "MANUFACTURE#1");
        assert_eq!(phase.build_cost.items.len(), 1);
        assert_eq!(phase.build_cost.items[0].id, "3131");
        assert_eq!(phase.build_cost.items[0].count, 1);
        assert_eq!(phase.build_cost.items[0].ty, 3, "MATERIAL");
        assert_eq!(phase.build_cost.labor, 10);
        assert_eq!(phase.build_cost.time, 0);
        let power = room_phase(&package, "POWER", 1).expect("power phase");
        assert_eq!(power.electricity, 60);
        assert!(room_phase(&package, "MANUFACTURE", 4).is_none());
        assert!(room_phase(&package, "NOT_A_ROOM", 1).is_none());
    }

    #[test]
    fn builds_empty_slot_charges_cost_and_sets_timer() {
        let Some(package) = package() else {
            return;
        };
        let mut state = state(SAVE_BASE);
        let outcome = build_room(&mut state, Some(&package), "slot_1", "DORMITORY", TS).expect("build");
        assert!(outcome.built);
        assert_eq!(outcome.reject, None);
        assert_eq!(outcome.room_count, 4, "3 occupied slots + the new one");
        assert_eq!(state.get_i64(&["building", "roomSlots", "slot_1", "state"]), Some(1));
        assert_eq!(
            state.get(&["building", "roomSlots", "slot_1", "roomId"]).and_then(|v| v.as_str().map(str::to_string)),
            Some("DORMITORY".to_string())
        );
        assert_eq!(state.get_i64(&["building", "roomSlots", "slot_1", "level"]), Some(1));
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_1", "completeConstructTime"]),
            Some(TS + 1)
        );
        assert_eq!(state.inventory_count("3131"), 4);
        assert_eq!(
            state.get_i64(&["building", "status", "labor", "value"]),
            Some(215)
        );
        assert_eq!(
            state.get_i64(&["building", "maxLevelReached", "DORMITORY"]),
            Some(1)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "DORMITORY", "slot_1", "state"]),
            Some(1)
        );

        let delta = delta(&mut state);
        let modified = delta.pointer("/playerDataDelta/modified").expect("modified");
        assert_eq!(
            modified.pointer("/building/roomSlots/slot_1/state").and_then(|v| v.as_i64()),
            Some(1)
        );
        assert_eq!(
            modified.pointer("/building/roomSlots/slot_1/roomId").and_then(|v| v.as_str()),
            Some("DORMITORY")
        );
        assert_eq!(
            modified.pointer("/building/roomSlots/slot_1/completeConstructTime").and_then(|v| v.as_i64()),
            Some(TS + 1)
        );
        assert_eq!(modified.pointer("/inventory/3131").and_then(|v| v.as_i64()), Some(4));
        assert_eq!(
            modified.pointer("/building/status/labor/value").and_then(|v| v.as_i64()),
            Some(215)
        );
        assert_eq!(
            modified.pointer("/building/maxLevelReached/DORMITORY").and_then(|v| v.as_i64()),
            Some(1)
        );
    }

    #[test]
    fn unknown_slot_and_unknown_room_are_rejected() {
        let Some(package) = package() else {
            return;
        };
        let mut state = state(SAVE_BASE);
        let outcome = build_room(&mut state, Some(&package), "slot_99", "DORMITORY", TS).expect("build");
        assert!(!outcome.built);
        assert_eq!(outcome.reject, Some(BuildReject::UnknownRoomSlot));

        let outcome = build_room(&mut state, Some(&package), "slot_1", "NOT_A_ROOM", TS).expect("build");
        assert!(!outcome.built);
        assert_eq!(outcome.reject, Some(BuildReject::UnknownRoom));

        let outcome = build_room(&mut state, None, "slot_1", "DORMITORY", TS).expect("build");
        assert!(!outcome.built);
        assert_eq!(outcome.reject, Some(BuildReject::UnknownRoom));
        assert!(
            state.take_delta_json().is_none(),
            "rejected builds must not touch state"
        );
    }

    #[test]
    fn insufficient_items_are_rejected() {
        let Some(package) = package() else {
            return;
        };
        let mut state = state(SAVE_BROKE);
        let outcome = build_room(&mut state, Some(&package), "slot_1", "DORMITORY", TS).expect("build");
        assert!(!outcome.built);
        assert_eq!(
            outcome.reject,
            Some(BuildReject::CannotAfford {
                id: "3131".to_string(),
                need: 1,
                have: 0,
            })
        );
        assert_eq!(state.get_i64(&["building", "roomSlots", "slot_1", "state"]), Some(0));
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn power_shortage_is_rejected() {
        let Some(package) = package() else {
            return;
        };
        let mut state = state(SAVE_NO_POWER);
        let outcome = build_room(&mut state, Some(&package), "slot_1", "DORMITORY", TS).expect("build");
        assert!(!outcome.built);
        assert_eq!(
            outcome.reject,
            Some(BuildReject::PowerShortage {
                balance: 0,
                old_electricity: 0,
                new_electricity: -10,
            })
        );
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn unmet_unlock_condition_is_rejected() {
        let Some(package) = package() else {
            return;
        };
        let mut state = state(SAVE_NO_CONTROL);
        let outcome = build_room(&mut state, Some(&package), "slot_1", "MANUFACTURE", TS).expect("build");
        assert!(!outcome.built);
        assert_eq!(
            outcome.reject,
            Some(BuildReject::UnlockUnsatisfied {
                cond_id: "MANUFACTURE#1".to_string(),
            })
        );
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn rebuild_same_room_keeps_power_balance_and_restarts_timer() {
        let Some(package) = package() else {
            return;
        };
        let mut state = state(SAVE_BASE);
        let outcome = build_room(&mut state, Some(&package), "slot_3", "POWER", TS).expect("build");
        assert!(outcome.built);
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_3", "state"]),
            Some(1)
        );
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_3", "completeConstructTime"]),
            Some(TS + 1)
        );
        assert_eq!(state.inventory_count("3131"), 4);
        assert_eq!(outcome.room_count, 3, "rebuilding an occupied slot does not add rooms");
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use dtnext_state::PlayerState;

    const TS: i64 = 1_760_000_000;
    const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

    fn slots_json(entries: &[(&str, &str, i64, i64, i64)]) -> String {
        // (slot_id, roomId, level, state, completeConstructTime)
        let mut out = String::new();
        for (index, (slot, room, level, state, finish)) in entries.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "\"{slot}\":{{\"roomId\":\"{room}\",\"level\":{level},\"state\":{state},\"charInstIds\":[],\"completeConstructTime\":{finish}}}"
            ));
        }
        out
    }

    fn save(entries: &[(&str, &str, i64, i64, i64)], inventory: &[(&str, i64)]) -> String {
        let slots = slots_json(entries);
        let mut inv = String::new();
        for (index, (id, count)) in inventory.iter().enumerate() {
            if index > 0 {
                inv.push(',');
            }
            inv.push_str(&format!("\"{id}\":{count}"));
        }
        format!(
            "{{\"status\":{{\"gold\":100}},\"inventory\":{{{inv}}},\"building\":{{\"status\":{{\"labor\":{{\"buffSpeed\":0,\"processPoint\":0,\"value\":225,\"maxValue\":225,\"lastUpdateTime\":0}}}},\"chars\":{{}},\"roomSlots\":{{{slots}}},\"rooms\":{{}},\"furniture\":{{}}}}}}"
        )
    }

    fn package() -> Option<Package> {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/pkg")
            .join(PKG_HASH);
        if !dir.join("manifest.json").is_file() {
            eprintln!("skip: package not found {}", dir.display());
            return None;
        }
        Some(Package::open(dir).expect("open package"))
    }

    fn load_state(save: &str) -> PlayerState {
        PlayerState::from_save_str(save).expect("parse synthetic save")
    }

    fn delta(state: &mut PlayerState) -> serde_json::Value {
        let text = state.take_delta_json().unwrap_or_else(|| "{}".to_string());
        serde_json::from_str(&text).expect("delta json")
    }

    fn base_slots() -> Vec<(&'static str, &'static str, i64, i64, i64)> {
        vec![
            ("slot_1", "", 0, 0, -1),
            ("slot_3", "POWER", 1, 2, -1),
            ("slot_4", "CONTROL", 3, 2, -1),
            ("slot_5", "MANUFACTURE", 1, 2, -1),
        ]
    }

    #[test]
    fn room_level_and_level_down_read_real_package() {
        let Some(package) = package() else {
            return;
        };
        assert_eq!(room_max_level(&package, "MANUFACTURE"), 3);
        assert_eq!(room_max_level(&package, "CONTROL"), 5);
        assert_eq!(room_max_level(&package, "POWER"), 3);
        assert_eq!(room_max_level(&package, "NOT_A_ROOM"), 0);
        assert!(room_can_level_down(&package, "MANUFACTURE"));
        assert!(room_can_level_down(&package, "POWER"));
        // FlatBuffers 省略默认值 false：不可降级房间的字段缺失
        assert!(!room_can_level_down(&package, "CONTROL"));
        assert!(!room_can_level_down(&package, "WORKSHOP"));
        assert!(!room_can_level_down(&package, "TRAINING"));
        // 房间类型本身未知时按 true 容错（对齐参考实现 undefined -> true）
        assert!(room_can_level_down(&package, "NOT_A_ROOM"));
    }

    #[test]
    fn upgrade_charges_cost_and_sets_upgrading_state() {
        let Some(package) = package() else {
            return;
        };
        let mut state = load_state(&save(&base_slots(), &[("3131", 5), ("3132", 3)]));
        let outcome = upgrade_room(&mut state, Some(&package), "slot_5", 2).expect("upgrade");
        assert!(outcome.upgraded);
        assert_eq!(outcome.reject, None);
        assert_eq!(outcome.level, 2);
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "level"]),
            Some(2)
        );
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "state"]),
            Some(1),
            "升级中，completeUpgradeRoom 才置 2"
        );
        assert_eq!(state.inventory_count("3132"), 0);
        assert_eq!(
            state.get_i64(&["building", "status", "labor", "value"]),
            Some(165)
        );
        assert_eq!(
            state.get_i64(&["building", "maxLevelReached", "MANUFACTURE"]),
            Some(2)
        );
        // 参考实现不改写 completeConstructTime（-1 保持）
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "completeConstructTime"]),
            Some(-1)
        );

        let delta = delta(&mut state);
        let modified = delta.pointer("/playerDataDelta/modified").expect("modified");
        assert_eq!(
            modified
                .pointer("/building/roomSlots/slot_5/level")
                .and_then(|v| v.as_i64()),
            Some(2)
        );
        assert_eq!(
            modified
                .pointer("/building/roomSlots/slot_5/state")
                .and_then(|v| v.as_i64()),
            Some(1)
        );
        assert_eq!(
            modified.pointer("/inventory/3132").and_then(|v| v.as_i64()),
            Some(0)
        );
        assert_eq!(
            modified
                .pointer("/building/status/labor/value")
                .and_then(|v| v.as_i64()),
            Some(165)
        );
        assert_eq!(
            modified
                .pointer("/building/maxLevelReached/MANUFACTURE")
                .and_then(|v| v.as_i64()),
            Some(2)
        );
    }

    #[test]
    fn upgrade_clamps_target_level_to_max_phase() {
        let Some(package) = package() else {
            return;
        };
        let mut slots = base_slots();
        // CONTROL 升到 L4 以满足 MANUFACTURE#3 的解锁条件
        slots[2] = ("slot_4", "CONTROL", 4, 2, -1);
        let mut state = load_state(&save(&slots, &[("3131", 5), ("3133", 5)]));
        let outcome = upgrade_room(&mut state, Some(&package), "slot_5", 9).expect("upgrade");
        assert!(outcome.upgraded);
        assert_eq!(outcome.level, 3, "目标 9 钳制到最大等级 3");
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "level"]),
            Some(3)
        );
        assert_eq!(state.inventory_count("3133"), 0);
    }

    #[test]
    fn upgrade_without_space_or_room_is_rejected() {
        let Some(package) = package() else {
            return;
        };
        let mut slots = base_slots();
        slots[3] = ("slot_5", "MANUFACTURE", 3, 2, -1);
        let mut state = load_state(&save(&slots, &[("3133", 5)]));
        let outcome = upgrade_room(&mut state, Some(&package), "slot_5", 3).expect("upgrade");
        assert!(!outcome.upgraded);
        assert_eq!(
            outcome.reject,
            Some(UpgradeReject::AlreadyMaxLevel { level: 3 })
        );
        assert!(state.take_delta_json().is_none(), "拒绝不写状态");

        let outcome = upgrade_room(&mut state, Some(&package), "slot_1", 2).expect("upgrade");
        assert_eq!(outcome.reject, Some(UpgradeReject::NoRoom));

        let outcome = upgrade_room(&mut state, Some(&package), "slot_99", 2).expect("upgrade");
        assert_eq!(outcome.reject, Some(UpgradeReject::UnknownRoomSlot));
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn upgrade_requires_unlock_and_materials() {
        let Some(package) = package() else {
            return;
        };
        // 没有 CONTROL：MANUFACTURE#2 解锁条件（CONTROL 达到 L3）不满足
        let slots = vec![
            ("slot_1", "", 0, 0, -1),
            ("slot_3", "POWER", 1, 2, -1),
            ("slot_5", "MANUFACTURE", 1, 2, -1),
        ];
        let mut state = load_state(&save(&slots, &[("3132", 3)]));
        let outcome = upgrade_room(&mut state, Some(&package), "slot_5", 2).expect("upgrade");
        assert_eq!(
            outcome.reject,
            Some(UpgradeReject::UnlockUnsatisfied {
                cond_id: "MANUFACTURE#2".to_string()
            })
        );
        assert!(state.take_delta_json().is_none());

        // 材料不足（3132 = 0）
        let mut state = load_state(&save(&base_slots(), &[("3132", 0)]));
        let outcome = upgrade_room(&mut state, Some(&package), "slot_5", 2).expect("upgrade");
        assert_eq!(
            outcome.reject,
            Some(UpgradeReject::CannotAfford {
                id: "3132".to_string(),
                need: 3,
                have: 0
            })
        );
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn upgrade_rejects_when_power_balance_goes_negative() {
        let Some(package) = package() else {
            return;
        };
        // 余额 10（POWER L1 60 - MANUFACTURE L2 30 - TRADING L1 10 - DORMITORY L1 10），
        // 制造站升 L3 后多耗 30 → 10 - (-30) + (-60) = -20 < 0
        let slots = vec![
            ("slot_3", "POWER", 1, 2, -1),
            ("slot_4", "CONTROL", 4, 2, -1),
            ("slot_5", "MANUFACTURE", 2, 2, -1),
            ("slot_6", "TRADING", 1, 2, -1),
            ("slot_7", "DORMITORY", 1, 2, -1),
        ];
        let mut state = load_state(&save(&slots, &[("3133", 5)]));
        let outcome = upgrade_room(&mut state, Some(&package), "slot_5", 3).expect("upgrade");
        assert_eq!(
            outcome.reject,
            Some(UpgradeReject::PowerShortage {
                balance: 10,
                old_electricity: -30,
                new_electricity: -60
            })
        );
        assert!(state.take_delta_json().is_none());
        assert_eq!(state.inventory_count("3133"), 5, "拒绝不扣成本");
    }

    #[test]
    fn complete_sets_state_two_only_for_finished_slots_and_refreshes_event() {
        let slots = vec![
            ("slot_3", "POWER", 1, 2, TS - 100),
            ("slot_5", "MANUFACTURE", 1, 1, TS - 5),
            ("slot_6", "MANUFACTURE", 1, 1, TS + 50),
        ];
        let mut state = load_state(&save(&slots, &[]));
        let outcome = complete_upgrade_room(&mut state, TS).expect("complete");
        assert_eq!(outcome.completed, vec!["slot_5".to_string()]);
        assert_eq!(
            outcome.event_building,
            crate::reset::next_daily_boundary(TS)
        );
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "state"]),
            Some(2)
        );
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_6", "state"]),
            Some(1),
            "未到时间的槽位保持建造中"
        );
        assert_eq!(
            state.get_i64(&["event", "building"]),
            Some(crate::reset::next_daily_boundary(TS))
        );
        let delta = delta(&mut state);
        let modified = delta.pointer("/playerDataDelta/modified").expect("modified");
        assert_eq!(
            modified
                .pointer("/building/roomSlots/slot_5/state")
                .and_then(|v| v.as_i64()),
            Some(2)
        );
        assert_eq!(
            modified.pointer("/event/building").and_then(|v| v.as_i64()),
            Some(crate::reset::next_daily_boundary(TS))
        );
    }

    #[test]
    fn complete_is_idempotent_for_same_ts() {
        let slots = vec![("slot_5", "MANUFACTURE", 1, 1, TS - 5)];
        let mut state = load_state(&save(&slots, &[]));
        complete_upgrade_room(&mut state, TS).expect("complete");
        let _ = state.take_delta_json();
        let outcome = complete_upgrade_room(&mut state, TS).expect("complete again");
        assert!(outcome.completed.is_empty());
        assert!(
            state.take_delta_json().is_none(),
            "同一 ts 重复完成不产生新 delta"
        );
    }

    #[test]
    fn degrade_lowers_level_and_rejects_protected_rooms() {
        let Some(package) = package() else {
            return;
        };
        let slots = vec![
            ("slot_1", "", 0, 0, -1),
            ("slot_3", "POWER", 1, 2, -1),
            ("slot_4", "CONTROL", 3, 2, -1),
            ("slot_5", "MANUFACTURE", 2, 1, -1),
        ];
        let mut state = load_state(&save(&slots, &[]));
        let outcome = degrade_room(&mut state, Some(&package), "slot_5").expect("degrade");
        assert!(outcome.degraded);
        assert_eq!(outcome.level, 1);
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "level"]),
            Some(1)
        );
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_5", "state"]),
            Some(2)
        );
        let delta = delta(&mut state);
        assert_eq!(
            delta
                .pointer("/playerDataDelta/modified/building/roomSlots/slot_5/level")
                .and_then(|v| v.as_i64()),
            Some(1)
        );

        let outcome = degrade_room(&mut state, Some(&package), "slot_4").expect("degrade control");
        assert_eq!(outcome.reject, Some(DegradeReject::NotDegradable));

        let outcome = degrade_room(&mut state, Some(&package), "slot_3").expect("degrade power");
        assert_eq!(outcome.reject, Some(DegradeReject::AtMinLevel));

        let outcome = degrade_room(&mut state, Some(&package), "slot_1").expect("degrade empty");
        assert_eq!(outcome.reject, Some(DegradeReject::NoRoom));

        let outcome = degrade_room(&mut state, Some(&package), "slot_99").expect("degrade unknown");
        assert_eq!(outcome.reject, Some(DegradeReject::UnknownRoomSlot));
    }

    #[test]
    fn degrade_power_room_is_rejected_when_balance_would_go_negative() {
        let Some(package) = package() else {
            return;
        };
        // 余额 50（POWER L2 130 - MANUFACTURE L3 60 - TRADING L1 10 - DORMITORY L1 10）；
        // 发电站降 L1 后 50 - 130 + 60 = -20 < 0
        let slots = vec![
            ("slot_3", "POWER", 2, 2, -1),
            ("slot_5", "MANUFACTURE", 3, 2, -1),
            ("slot_6", "TRADING", 1, 2, -1),
            ("slot_7", "DORMITORY", 1, 2, -1),
        ];
        let mut state = load_state(&save(&slots, &[]));
        let outcome = degrade_room(&mut state, Some(&package), "slot_3").expect("degrade");
        assert_eq!(
            outcome.reject,
            Some(DegradeReject::PowerShortage {
                balance: 50,
                old_electricity: 130,
                new_electricity: 60
            })
        );
        assert!(state.take_delta_json().is_none());
        assert_eq!(
            state.get_i64(&["building", "roomSlots", "slot_3", "level"]),
            Some(2)
        );
    }
}
