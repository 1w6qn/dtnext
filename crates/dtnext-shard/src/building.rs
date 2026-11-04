//! 基建时间线 tick（M2 /building/sync）。
//!
//! 维护客户端用来调度下一次 sync 的"未来时刻"字段：
//! - MANUFACTURE：先累计生产（processPoint/outputSolutionCnt，见 dtnext_rules::manufacture），
//!   再按剩余计划与有效速度重算 completeWorkTime；
//! - TRADING/MEETING/HIRE：过去/缺失的 completeWorkTime 推进到未来；
//! - event.building 指向下一个最近事件（min(04:00/16:00 重置边界, 最小未来 completeWorkTime)）。
//!
//! 配方表缺失时 MANUFACTURE 退回"剩余时间保持不变"的旧行为（生产暂停但界面倒计时正常）。
//! 本切片**不**结算产物（客户端调用结算端点时才入包）。

use std::collections::HashMap;

use anyhow::Result;
use serde_json::{Map, Value};

use dtnext_rules::{accrue_manufacture, accrue_passive, BuildingConstants, ManufactFormula};
use dtnext_state::PlayerState;

/// 游戏重置边界时区：UTC+8（客户端 04:00 / 16:00 基建重置）。
pub const GAME_RESET_UTC_OFFSET_SECONDS: i64 = 8 * 3600;

/// 缺少可推导进度时的兜底前移秒数。
const FALLBACK_REFRESH_SECONDS: i64 = 600;
/// 单次 tick 允许的最大前移（防止损坏存档里的荒谬值）。
const MAX_REFRESH_SECONDS: i64 = 7 * 24 * 3600;

/// 推进一个玩家的基建时间线；返回是否真的改动了状态。
///
/// 先结算被动项（充能恢复 / 心情 AP / 信赖，顺序对齐参考实现 _advanceBuilding），
/// 再推进各房间倒计时与 event.building 边界。
pub fn tick(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    constants: &BuildingConstants,
    ts: i64,
) -> Result<bool> {
    let accrual = accrue_passive(player, constants, ts)?;
    let mut changed = accrual.changed();
    let Some(rooms) = player.get(&["building", "rooms"]) else {
        return Ok(changed);
    };
    let Some(rooms_obj) = rooms.as_object() else {
        return Ok(false);
    };
    // 先只读遍历房间对象，写操作在循环内通过 player 进行（rooms 是独立克隆）。
    let mut updates: Vec<(Vec<String>, i64)> = Vec::new();
    let mut future_cwts: Vec<i64> = Vec::new();
    for (rtype, rooms_by_type) in rooms_obj {
        let Some(type_obj) = rooms_by_type.as_object() else {
            continue;
        };
        for (slot_id, room) in type_obj {
            let Some(room_obj) = room.as_object() else {
                continue;
            };
            if rtype == "MANUFACTURE" {
                if let Some((next, did_change)) =
                    tick_manufacture(player, formulas, slot_id, room_obj, ts)?
                {
                    changed |= did_change;
                    if let Some(next) = next {
                        updates.push((cwt_path(rtype, slot_id), next));
                        if next > ts {
                            future_cwts.push(next);
                        }
                    }
                    continue;
                }
            }
            let Some(cwt) = room_obj.get("completeWorkTime").and_then(Value::as_i64) else {
                continue;
            };
            if cwt == -1 {
                // 官方语义：-1 = 无倒计时（待收取/停摆），保持原值。
                continue;
            }
            if cwt >= ts {
                future_cwts.push(cwt);
                continue;
            }
            let next = refreshed_cwt(rtype, room_obj, ts);
            updates.push((cwt_path(rtype, slot_id), next));
            if next > ts {
                future_cwts.push(next);
            }
        }
    }

    for (path, value) in &updates {
        let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
        if player.set_i64(&path_refs, *value)? {
            changed = true;
        }
    }

    // event.building = min(下一个 04:00/16:00 边界, 最小未来 completeWorkTime)
    // —— 客户端在 event.building 时刻触发下一次 /building/sync。
    let boundary = next_daily_boundary(ts);
    let earliest = future_cwts.iter().copied().min().unwrap_or(boundary);
    let target = boundary.min(earliest);
    if player.get_i64(&["event", "building"]) != Some(target) {
        player.set_i64(&["event", "building"], target)?;
        changed = true;
    }

    // building/sync 的 delta 恒带完整 building（客户端渲染各房间倒计时所需）。
    player.mark_partition_whole("building");
    Ok(changed)
}

/// 制造站：累计生产并重算倒计时。
///
/// 返回 `None` 表示该槽位不适用新逻辑（非运行中/配方未知），调用方退回旧的前移行为；
/// 返回 `Some((Option<new_cwt>, changed))` 时由调用方写入 completeWorkTime。
fn tick_manufacture(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    room: &Map<String, Value>,
    ts: i64,
) -> Result<Option<(Option<i64>, bool)>> {
    if room.get("state").and_then(Value::as_i64) != Some(1) {
        return Ok(None);
    }
    let Some(formula) = room
        .get("formulaId")
        .and_then(Value::as_str)
        .and_then(|id| formulas.get(id))
    else {
        return Ok(None);
    };
    let last_update = room.get("lastUpdateTime").and_then(Value::as_i64);
    let accrual = accrue_manufacture(player, formulas, slot_id, ts)?;
    // accrue_manufacture 在做了推进时一定会刷新 lastUpdateTime。
    let changed = last_update != player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let remain = player
        .get_i64(&slot_field(slot_id, "remainSolutionCnt"))
        .unwrap_or(accrual.remain_solution_cnt);
    let next = if remain > 0 {
        let process_point = player
            .get_f64(&slot_field(slot_id, "processPoint"))
            .unwrap_or(accrual.process_point);
        let speed_bonus = player
            .get(&slot_field(slot_id, "buff"))
            .and_then(|buff| buff.get("speed").and_then(Value::as_f64))
            .unwrap_or(0.0);
        let speed = (1.0 + speed_bonus).max(f64::EPSILON);
        let left = (formula.cost_point as f64 - process_point).max(0.0);
        let seconds = (left / speed).ceil().max(1.0) as i64;
        ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS))
    } else {
        // 计划耗尽：-1 = 待收取，客户端不会因过期事件无限 sync。
        -1
    };
    let current = room.get("completeWorkTime").and_then(Value::as_i64);
    let next = if current == Some(next) { None } else { Some(next) };
    Ok(Some((next, changed)))
}

fn slot_field<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "MANUFACTURE", slot_id, field]
}

fn cwt_path(rtype: &str, slot_id: &str) -> Vec<String> {
    vec![
        "building".to_owned(),
        "rooms".to_owned(),
        rtype.to_owned(),
        slot_id.to_owned(),
        "completeWorkTime".to_owned(),
    ]
}

/// 计算一个过去/缺失的 completeWorkTime 应前移到哪个未来时刻（配方缺失时的旧行为）。
fn refreshed_cwt(rtype: &str, room: &Map<String, Value>, ts: i64) -> i64 {
    match rtype {
        "MANUFACTURE" => {
            let remain = room
                .get("remainSolutionCnt")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if remain <= 0 {
                return -1;
            }
            // 无配方数据 → 不结算生产，让剩余时间保持不变。
            let remaining = room
                .get("completeWorkTime")
                .and_then(Value::as_i64)
                .zip(room.get("lastUpdateTime").and_then(Value::as_i64))
                .map(|(cwt, last)| cwt - last)
                .filter(|remaining| *remaining > 0)
                .unwrap_or(FALLBACK_REFRESH_SECONDS);
            ts.saturating_add(remaining.clamp(1, MAX_REFRESH_SECONDS))
        }
        "TRADING" => {
            // 下一订单刷新时刻：now + (maxPoint - processPoint) / speed。
            if let Some(next) = room.get("next").and_then(Value::as_object) {
                let max_point = next.get("maxPoint").and_then(Value::as_i64);
                let process_point = next.get("processPoint").and_then(Value::as_i64);
                if let (Some(max_point), Some(process_point)) = (max_point, process_point) {
                    let speed = next
                        .get("speed")
                        .and_then(Value::as_f64)
                        .filter(|speed| *speed > 0.0)
                        .unwrap_or(1.0);
                    let left = (max_point - process_point).max(0) as f64;
                    let seconds = (left / speed).ceil().max(1.0) as i64;
                    return ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS));
                }
            }
            ts.saturating_add(FALLBACK_REFRESH_SECONDS)
        }
        // 会客室/招募：推进到下一个 04:00/16:00 重置边界（官方为分钟级事件，私服无精确阈值）。
        "MEETING" | "HIRE" => next_daily_boundary(ts),
        _ => ts.saturating_add(FALLBACK_REFRESH_SECONDS),
    }
}

/// 下一个 04:00 / 16:00（UTC+8）基建重置边界；ts 恰在边界上时返回该边界之后的下一个
/// （与旧实现一致：ms <= t4 取 t4、ms <= t16 取 t16，其余取次日 04:00）。
pub fn next_daily_boundary(ts: i64) -> i64 {
    let local = ts.saturating_add(GAME_RESET_UTC_OFFSET_SECONDS);
    let day = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let four = 4 * 3600;
    let sixteen = 16 * 3600;
    let target_local = if secs <= four {
        day * 86_400 + four
    } else if secs <= sixteen {
        day * 86_400 + sixteen
    } else {
        (day + 1) * 86_400 + four
    };
    target_local.saturating_sub(GAME_RESET_UTC_OFFSET_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVE: &str = r#"{
      "building": {
        "status": {},
        "chars": {},
        "roomSlots": {},
        "rooms": {
          "MANUFACTURE": {
            "slot_1": { "state": 1, "formulaId": "4", "remainSolutionCnt": 73,
                        "lastUpdateTime": 1000, "completeWorkTime": 1833, "processPoint": 10 }
          },
          "TRADING": {
            "slot_2": { "state": 1, "lastUpdateTime": 1000, "completeWorkTime": 1500,
                        "next": { "maxPoint": 1000, "processPoint": 400, "speed": 2 } }
          },
          "MEETING": {
            "slot_3": { "state": 1, "lastUpdateTime": 1000, "completeWorkTime": 1200, "processPoint": 1 }
          },
          "POWER": {
            "slot_4": { "buff": {}, "presetQueue": [] }
          }
        },
        "furniture": {}
      },
      "event": { "building": 1 }
    }"#;

    /// 合成存档没有 labor/chars 数据，被动结算用默认常数即可（不产生增量）。
    const CONSTANTS: BuildingConstants = BuildingConstants {
        labor_recover_time: 360,
        basic_favor_per_day: 720,
    };

    fn no_formulas() -> HashMap<String, ManufactFormula> {
        HashMap::new()
    }

    fn formula4(cost_point: i64) -> HashMap<String, ManufactFormula> {
        let mut formulas = HashMap::new();
        formulas.insert(
            "4".to_owned(),
            ManufactFormula {
                formula_id: "4".to_owned(),
                item_id: "F_GOLD".to_owned(),
                count: 1,
                cost_point,
                costs: Vec::new(),
            },
        );
        formulas
    }

    fn cwt(state: &mut PlayerState, rtype: &str, slot: &str) -> i64 {
        state
            .get_i64(&["building", "rooms", rtype, slot, "completeWorkTime"])
            .unwrap_or(0)
    }

    #[test]
    fn daily_boundary_is_utc_plus_8_04_or_16() {
        // 1_700_000_000 = 2023-11-15 06:13:20 +08:00 → 当日下一边界是 16:00 +08 = 08:00 UTC。
        assert_eq!(next_daily_boundary(1_700_000_000), 1_700_035_200);
        // 16:00 +08 恰好是边界 → 按旧实现（ms <= t16）取该边界本身。
        assert_eq!(next_daily_boundary(1_700_035_200), 1_700_035_200);
    }

    #[test]
    fn tick_refreshes_past_deadlines_and_keeps_future_ones() {
        let mut state = PlayerState::from_save_str(SAVE).unwrap();
        let ts = 1_700_000_000;
        assert!(tick(&mut state, &no_formulas(), &CONSTANTS, ts).unwrap());
        // MANUFACTURE：无配方数据 → 剩余 833s 保持不变 → ts + 833。
        assert_eq!(cwt(&mut state, "MANUFACTURE", "slot_1"), ts + 833);
        // TRADING：(1000-400)/2 = 300s。
        assert_eq!(cwt(&mut state, "TRADING", "slot_2"), ts + 300);
        // MEETING：下一个 04:00/16:00 边界。
        assert_eq!(cwt(&mut state, "MEETING", "slot_3"), next_daily_boundary(ts));
        // event.building = min(边界, 最早未来 cwt)。
        assert_eq!(state.get_i64(&["event", "building"]), Some(ts + 300));
    }

    #[test]
    fn manufacture_accrues_and_recomputes_deadline() {
        let mut state = PlayerState::from_save_str(SAVE).unwrap();
        let ts = 1_700_000_000;
        let before = state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_1", "processPoint"]);
        assert_eq!(before, Some(10));
        // costPoint=100：elapsed=1_699_999_000 秒，产出被 remain 钳制为 73，余料进 processPoint。
        tick(&mut state, &formula4(100), &CONSTANTS, ts).unwrap();
        assert_eq!(
            state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_1", "remainSolutionCnt"]),
            Some(0)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_1", "outputSolutionCnt"]),
            Some(73)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_1", "lastUpdateTime"]),
            Some(ts)
        );
        // 计划耗尽 → completeWorkTime = -1。
        assert_eq!(cwt(&mut state, "MANUFACTURE", "slot_1"), -1);
    }

    #[test]
    fn manufacture_deadline_uses_actual_progress() {
        let mut state = PlayerState::from_save_str(SAVE).unwrap();
        let ts = 1000 + 10;
        // costPoint=1000、speed=1、processPoint 从 10 涨到 20 → 剩 980s。
        tick(&mut state, &formula4(1000), &CONSTANTS, ts).unwrap();
        assert_eq!(cwt(&mut state, "MANUFACTURE", "slot_1"), ts + 980);
    }

    #[test]
    fn tick_is_idempotent_for_same_ts() {
        let mut state = PlayerState::from_save_str(SAVE).unwrap();
        let ts = 1_700_000_000;
        tick(&mut state, &no_formulas(), &CONSTANTS, ts).unwrap();
        let before = state.to_bytes();
        tick(&mut state, &no_formulas(), &CONSTANTS, ts).unwrap();
        assert_eq!(state.to_bytes(), before);
    }

    #[test]
    fn exhausted_manufacture_becomes_stopped() {
        let save = r#"{"building":{"rooms":{"MANUFACTURE":{"slot_1":{"state":1,"remainSolutionCnt":0,"lastUpdateTime":1000,"completeWorkTime":1200}}}}}"#;
        let mut state = PlayerState::from_save_str(save).unwrap();
        tick(&mut state, &no_formulas(), &CONSTANTS, 1_700_000_000).unwrap();
        assert_eq!(
            state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_1", "completeWorkTime"]),
            Some(-1)
        );
    }

    #[test]
    fn minimal_state_without_building_rooms_is_noop() {
        let mut state = PlayerState::default_minimal();
        tick(&mut state, &no_formulas(), &CONSTANTS, 1_700_000_000).unwrap();
        // 最小状态没有 event 分区，但 tick 会补一个未来 event.building。
        assert!(state.get_i64(&["event", "building"]).unwrap_or(0) > 1_700_000_000);
    }
}
