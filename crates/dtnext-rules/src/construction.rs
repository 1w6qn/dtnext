//! 房间建造切片：/building/buildRoom（建造房间 = 占一个槽位、扣成本、起建造计时）。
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

/// 槽位里某房间类型的最大等级（当前等级；maxLevelReached 只用于配方解锁）。
fn max_level_of_flag(slots: &serde_json::Map<String, Value>, flag: i64) -> i64 {
    let mut max_level = 0;
    for slot in slots.values() {
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        if room_id.is_empty() || room_type_flag(room_id) != Some(flag) {
            continue;
        }
        let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        max_level = max_level.max(level);
    }
    max_level
}

/// 功能房间数（roomId 非空且不是 ELEVATOR/CORRIDOR，level >= need_level）。
fn functional_count(slots: &serde_json::Map<String, Value>, need_level: i64) -> i64 {
    let mut count = 0;
    for slot in slots.values() {
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        if room_id.is_empty() || room_id == ELEVATOR_ROOM || room_id == CORRIDOR_ROOM {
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
/// - Type = FUNCTIONAL（3710）：功能房间数（不含电梯/走廊）达到 Level 的数量 >= Count；
/// - 其它：该房间类型的最大等级 >= Level（同类型多项独立判定，与参考实现一致）。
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
        if ty == ROOM_TYPE_FUNCTIONAL {
            if functional_count(slots, need_level) < need_count {
                return false;
            }
            continue;
        }
        if max_level_of_flag(slots, ty) < need_level {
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
