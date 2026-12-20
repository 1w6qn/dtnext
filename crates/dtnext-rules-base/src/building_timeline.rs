use std::collections::HashMap;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{next_daily_boundary, BuildingConstants, ClueConstants, ManufactFormula, TradingConstants};

mod activation;
pub use activation::{ActivationFlag, CURRENT_VERSION, BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE, BUILDING_ELAPSED_CONTROL_FACTION_ROSTER, BUILDING_ELAPSED_SKILL_DATA_FIXES};

const NO_COUNTDOWN: i64 = -1;
const FALLBACK_REFRESH_SECONDS: i64 = 600;
const MAX_REFRESH_SECONDS: i64 = 7 * 24 * 3600;

#[derive(Clone, Copy)]
pub struct BuildingTickResources<'a> {
    pub formulas: &'a HashMap<String, ManufactFormula>,
    pub constants: &'a BuildingConstants,
    pub trading: &'a TradingConstants,
    pub clue: &'a ClueConstants,
    pub package: Option<&'a Package>,
}

pub fn tick_elapsed(
    player: &mut PlayerState,
    resources: BuildingTickResources<'_>,
    ts: i64,
    version: u8,
) -> Result<bool> {
    let BuildingTickResources {
        formulas,
        constants,
        trading,
        clue,
        package,
    } = resources;
    if !player.contains(&["building"]) {
        return Ok(false);
    }
    let clock = crate::accrue::building_clock(player);
    let activation = activation::ActivationPlan::collect(player, package, version);
    if activation.is_empty() && clock.is_some_and(|last| last >= ts) {
        return Ok(false);
    }
    let ts = ts.max(clock.unwrap_or(ts));
    activation.before_advance(player, ts)?;
    let favor_before = crate::building_report::assist_report_favor_snapshot(player);
    player.mark_partition_whole("building");
    crate::accrue::advance_building(
        player, package, constants, formulas, trading, clue, ts,
    )?;
    activation.after_advance(player, ts)?;
    if activation.refresh_scales(clock == Some(ts)) {
        crate::recompute_char_scales_at(player, package, ts)?;
    }
    let favor_after = crate::building_report::assist_report_favor_snapshot(player);
    crate::building_report::assist_report_record_favor(player, ts, &favor_before, &favor_after)?;
    refresh_events(player, formulas, trading, ts, package)?;
    Ok(true)
}

/// Run the same timeline as a natural sync, without leaving a future cursor or client event.
pub fn fast_forward(
    state: &mut PlayerState,
    resources: BuildingTickResources<'_>,
    now: i64,
    seconds: i64,
) -> Result<()> {
    let package = resources.package.ok_or_else(|| anyhow::anyhow!("基建快进需要内容包"))?;
    tick_elapsed(state, resources, now, CURRENT_VERSION)?;
    crate::accrue::fast_forward_work(
        state, package, resources.constants, resources.formulas, resources.trading, resources.clue,
        now, seconds,
    )?;
    refresh_events(state, resources.formulas, resources.trading, now, Some(package))
}

pub fn refresh_events(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    trading: &TradingConstants,
    ts: i64,
    package: Option<&Package>,
) -> Result<()> {
    let Some(room_types) = player.object_keys(&["building", "rooms"]) else {
        return Ok(());
    };
    let mut updates: Vec<(Vec<String>, i64)> = Vec::new();
    let mut future_cwts: Vec<i64> = Vec::new();
    for rtype in room_types {
        let Some(slot_keys) = player.object_keys(&["building", "rooms", rtype.as_str()]) else {
            continue;
        };
        for slot_id in slot_keys {
            if rtype == "RECYCLE" && crate::recycle::enabled(player) {
                if let Some(next) = player
                    .get_i64(&["building", "rooms", "RECYCLE", &slot_id, "completeWorkTime"])
                    .filter(|next| *next > ts)
                {
                    future_cwts.push(next);
                }
                continue;
            }
            if rtype == "MANUFACTURE" {
                if let Some((next, _)) = tick_manufacture(player, formulas, &slot_id, ts)?
                {
                    if player.get_i64(&slot_field(&slot_id, "completeWorkTime")) != Some(next) {
                        updates.push((cwt_path(&rtype, &slot_id), next));
                    }
                    if next > ts {
                        future_cwts.push(next);
                    }
                    continue;
                }
            }
            if rtype == "TRADING"
                && player.get_i64(&["building", "rooms", "TRADING", &slot_id, "state"]) == Some(1)
            {
                let level = player
                    .get_i64(&["building", "roomSlots", &slot_id, "level"])
                    .unwrap_or(1);
                let limit = player
                    .get_i64(&["building", "rooms", "TRADING", &slot_id, "stockLimit"])
                    .unwrap_or_else(|| trading.order_limit(level))
                    .max(1);
                let full = player
                    .array_len(&["building", "rooms", "TRADING", &slot_id, "stock"])
                    .is_some_and(|len| len as i64 >= limit);
                // 满单只停倒计时，腾出空位后仍从原有订单进度继续。
                let timeline_exists = player
                    .get_i64(&["building", "rooms", "TRADING", &slot_id, "next", "maxPoint"])
                    .is_some_and(|max| max > 0);
                if timeline_exists {
                    let speed = 1.0
                        + player
                            .get_f64(&["building", "rooms", "TRADING", &slot_id, "buff", "speed"])
                            .unwrap_or(0.0);
                    let speed =
                        crate::trading::current_order_rate(player, &slot_id, speed - 1.0);
                    player.set_f64(
                        &["building", "rooms", "TRADING", &slot_id, "next", "speed"],
                        speed,
                    )?;
                }
                let next = if full {
                    NO_COUNTDOWN
                } else {
                    refreshed_cwt(player, &rtype, &slot_id, ts)
                };
                if player.get_i64(&["building", "rooms", "TRADING", &slot_id, "completeWorkTime"])
                    != Some(next)
                {
                    updates.push((cwt_path(&rtype, &slot_id), next));
                }
                if next > ts {
                    future_cwts.push(next);
                }
                continue;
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
            if cwt == NO_COUNTDOWN {
                continue;
            }
            if cwt > ts {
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
        player.set_i64(&path_refs, *value)?;
    }

    // 客户端在 event.building 时刻触发下一次 /building/sync。
    let boundary = next_daily_boundary(ts);
    let earliest = future_cwts.iter().copied().min().unwrap_or(boundary);
    let mut target = boundary.min(earliest);
    if let Some(next) = crate::accrue::next_skill_boundary(player, ts, package) {
        target = target.min(next);
    }
    if crate::clue::ELAPSED_IDLE.enabled(player) {
        if let Some(package) = package {
            let constants = crate::clue::load_clue_constants(package);
            if let Some(next) =
                crate::clue::next_clue_completion(player, package, &constants, ts)?
            {
                target = target.min(next);
            }
        }
    }
    if player.get_i64(&["event", "building"]) != Some(target) {
        player.set_i64(&["event", "building"], target)?;
    }

    Ok(())
}

/// 倒计时未变也要计入下一事件，只有 None 才回退到通用前移。
pub fn tick_manufacture(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    ts: i64,
) -> Result<Option<(i64, bool)>> {
    let staffing_changed = crate::manufacture::refresh_staffing_state(player, slot_id, ts)?;
    if crate::manufacture::paused_for_staffing(player, slot_id) {
        return Ok(Some((NO_COUNTDOWN, staffing_changed)));
    }
    if player.get_i64(&slot_field(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(None);
    }
    let Some(formula) = crate::manufacture::formula_for(player, formulas, slot_id)? else {
        return Ok(None);
    };
    let last_update = player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let accrual = crate::manufacture::accrue_manufacture_with(player, &formula, slot_id, ts)?;
    let changed = last_update != player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let remain = player
        .get_i64(&slot_field(slot_id, "remainSolutionCnt"))
        .unwrap_or(accrual.remain_solution_cnt);
    let has_space =
        crate::manufacture::warehouse_available(player, &formula, slot_id, ts) != Some(0);
    let next = if remain > 0 && has_space {
        let process_point = player
            .get_f64(&slot_field(slot_id, "processPoint"))
            .unwrap_or(accrual.process_point);
        // buff 由技能投影按标量写回，但存档初始可能是嵌套对象：整体读小子对象更稳。
        let speed_bonus = player
            .get(&["building", "rooms", "MANUFACTURE", slot_id, "buff"])
            .and_then(|buff| buff.get("speed").and_then(serde_json::Value::as_f64))
            .unwrap_or(0.0);
        let speed = (1.0 + speed_bonus).max(f64::EPSILON);
        let points = formula.cost_point as f64;
        let left = crate::room_speed::stable_points(points - process_point, points).max(0.0);
        let seconds = crate::room_speed::work_ratio(left, speed).ceil().max(1.0) as i64;
        ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS))
    } else {
        NO_COUNTDOWN
    };
    Ok(Some((next, changed || staffing_changed)))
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

fn refreshed_cwt(player: &mut PlayerState, rtype: &str, slot_id: &str, ts: i64) -> i64 {
    match rtype {
        "MANUFACTURE" => {
            let remain = player
                .get_i64(&["building", "rooms", rtype, slot_id, "remainSolutionCnt"])
                .unwrap_or(0);
            if remain <= 0 {
                return NO_COUNTDOWN;
            }
            let remaining = player
                .get_i64(&["building", "rooms", rtype, slot_id, "completeWorkTime"])
                .zip(player.get_i64(&["building", "rooms", rtype, slot_id, "lastUpdateTime"]))
                .map(|(cwt, last)| cwt - last)
                .filter(|remaining| *remaining > 0)
                .unwrap_or(FALLBACK_REFRESH_SECONDS);
            ts.saturating_add(remaining.clamp(1, MAX_REFRESH_SECONDS))
        }
        "TRADING" => {
            // 贸易站整体写回 next 后，其内部字段不能再按路径读取。
            let next = player
                .get(&["building", "rooms", rtype, slot_id, "next"])
                .and_then(|value| value.as_object().cloned());
            if let Some(next) = next {
                let max_point = next.get("maxPoint").and_then(serde_json::Value::as_i64);
                // processPoint 是浮点（如 775.46），按整数读会永远落到兜底分支。
                let process_point = next.get("processPoint").and_then(serde_json::Value::as_f64);
                if let (Some(_), Some(process_point)) = (max_point, process_point) {
                    let speed = next
                        .get("speed")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|speed| *speed > 0.0)
                        .unwrap_or(1.0);
                    // 贸易站 processPoint 与制造站不同：原生客户端以它作为剩余工作量。
                    let left = process_point.max(0.0);
                    let seconds = crate::room_speed::work_ratio(left, speed).ceil().max(1.0) as i64;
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
