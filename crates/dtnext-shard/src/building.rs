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
use dtnext_data::Package;
use dtnext_rules::{
    accrue_manufacture, accrue_meeting, accrue_passive, accrue_training, accrue_trading,
    next_daily_boundary, BuildingConstants, ClueConstants, ManufactFormula, TradingConstants,
};
use dtnext_state::PlayerState;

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
    trading: &TradingConstants,
    clue: &ClueConstants,
    package: Option<&Package>,
    ts: i64,
) -> Result<bool> {
    // 本端点恒下发完整 building：先标 whole，tick 内的逐标量写入就不再记录脏路径
    // （每 tick 约 800 次写入，省掉这些路径字符串分配与哈希）。
    player.mark_partition_whole("building");
    let accrual = accrue_passive(player, constants, ts)?;
    // 任务事件：干员心情恢复（RecoverCharBaseAp）——参考实现在 _accrueCharAp 里按「本次恢复的干员数」累加。
    let mut mission_touched = 0usize;
    if accrual.ap_recovered > 0 {
        if let Some(package) = package {
            mission_touched += dtnext_rules::mission::on_recover_char_base_ap(
                player,
                package,
                accrual.ap_recovered as i64,
            )?;
        }
    }
    // 贸易站订单按时间模型逐笔生成（与 _accrueTrading 同序：被动项之后、房间倒计时之前）。
    let trading_accrual = accrue_trading(player, trading, ts)?;
    // 训练室专精进度（与领取请求前的按需结算同语义）。
    let training_accrual = accrue_training(player, ts)?;
    // 会客室线索搜集进度（官方 20 小时/份，含等级/氛围/干员/后勤技能加成与满库滞留）。
    let meeting_accrual = accrue_meeting(player, package, clue, ts)?;
    let mut changed = mission_touched > 0
        || accrual.changed()
        || trading_accrual.changed()
        || training_accrual.changed()
        || meeting_accrual.changed;
    // 只遍历键，再按标量叶子逐个读房间字段：不克隆 building.rooms（真实存档 32 KB，
    // 每次 tick 克隆一次约占 0.3-0.5 ms）。
    let Some(room_types) = player.object_keys(&["building", "rooms"]) else {
        return Ok(changed);
    };
    let mut updates: Vec<(Vec<String>, i64)> = Vec::new();
    let mut future_cwts: Vec<i64> = Vec::new();
    for rtype in room_types {
        let Some(slot_keys) = player.object_keys(&["building", "rooms", rtype.as_str()]) else {
            continue;
        };
        for slot_id in slot_keys {
            if rtype == "MANUFACTURE" {
                if let Some((next, did_change)) =
                    tick_manufacture(player, formulas, &slot_id, ts)?
                {
                    changed |= did_change;
                    if let Some(next) = next {
                        updates.push((cwt_path(&rtype, &slot_id), next));
                        if next > ts {
                            future_cwts.push(next);
                        }
                    }
                    continue;
                }
            }
            let cwt = player.get_i64(&[
                "building",
                "rooms",
                rtype.as_str(),
                slot_id.as_str(),
                "completeWorkTime",
            ]);
            let Some(cwt) = cwt else {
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
            let next = refreshed_cwt(player, &rtype, &slot_id, ts);
            updates.push((cwt_path(&rtype, &slot_id), next));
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
    ts: i64,
) -> Result<Option<(Option<i64>, bool)>> {
    if player.get_i64(&slot_field(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(None);
    }
    let Some(formula_id) = player.get_str(&slot_field(slot_id, "formulaId")) else {
        return Ok(None);
    };
    let Some(formula) = formulas.get(&formula_id) else {
        return Ok(None);
    };
    let last_update = player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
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
        // buff 由技能投影按标量写回，但存档初始可能是嵌套对象：整体读小子对象更稳。
        let speed_bonus = player
            .get(&["building", "rooms", "MANUFACTURE", slot_id, "buff"])
            .and_then(|buff| buff.get("speed").and_then(serde_json::Value::as_f64))
            .unwrap_or(0.0);
        let speed = (1.0 + speed_bonus).max(f64::EPSILON);
        let left = (formula.cost_point as f64 - process_point).max(0.0);
        let seconds = (left / speed).ceil().max(1.0) as i64;
        ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS))
    } else {
        // 计划耗尽：-1 = 待收取，客户端不会因过期事件无限 sync。
        -1
    };
    let current = player.get_i64(&slot_field(slot_id, "completeWorkTime"));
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
fn refreshed_cwt(player: &mut PlayerState, rtype: &str, slot_id: &str, ts: i64) -> i64 {
    match rtype {
        "MANUFACTURE" => {
            let remain = player
                .get_i64(&[
                    "building",
                    "rooms",
                    rtype,
                    slot_id,
                    "remainSolutionCnt",
                ])
                .unwrap_or(0);
            if remain <= 0 {
                return -1;
            }
            // 无配方数据 → 不结算生产，让剩余时间保持不变。
            let remaining = player
                .get_i64(&[
                    "building",
                    "rooms",
                    rtype,
                    slot_id,
                    "completeWorkTime",
                ])
                .zip(player.get_i64(&[
                    "building",
                    "rooms",
                    rtype,
                    slot_id,
                    "lastUpdateTime",
                ]))
                .map(|(cwt, last)| cwt - last)
                .filter(|remaining| *remaining > 0)
                .unwrap_or(FALLBACK_REFRESH_SECONDS);
            ts.saturating_add(remaining.clamp(1, MAX_REFRESH_SECONDS))
        }
        "TRADING" => {
            // 下一订单刷新时刻：now + (maxPoint - processPoint) / speed。
            // next 由 accrue_trading 整体写回（Value::Object → 原始字节叶子，其下的
            // maxPoint/processPoint 不能再按路径读），所以这里克隆这个小对象。
            let next = player
                .get(&["building", "rooms", rtype, slot_id, "next"])
                .and_then(|value| value.as_object().cloned());
            if let Some(next) = next {
                let max_point = next.get("maxPoint").and_then(serde_json::Value::as_i64);
                // processPoint 是浮点（如 775.46），按整数读会永远落到兜底分支。
                let process_point = next.get("processPoint").and_then(serde_json::Value::as_f64);
                if let (Some(max_point), Some(process_point)) = (max_point, process_point) {
                    let speed = next
                        .get("speed")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|speed| *speed > 0.0)
                        .unwrap_or(1.0);
                    let left = (max_point as f64 - process_point).max(0.0);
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
