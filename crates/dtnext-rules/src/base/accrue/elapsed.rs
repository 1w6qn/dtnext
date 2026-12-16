use super::{
    accrue_char_ap, accrue_favor, accrue_training_with_package, accrue_warmup, BuildingConstants,
};
use crate::clue::ClueConstants;
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};
use crate::building_skills::active_buffs_with_slot_selection;
use crate::manufacture::ManufactFormula;
use crate::mood::{MAX_AP, MOOD_AP_PER_POINT};
use crate::trading::TradingConstants;
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;
use std::collections::HashMap;

const CLOCK: &[&str] = &["building", "elapsedThrough"];
const LABOR_PROGRESS: &[&str] = &["building", "laborProgress"];
const LABOR_SPEED_SCALE: f64 = 10_000.0;
// 正常情况下限于房间库存与有限的暖机／心情档；挡住异常导入档造成的无界分段。
const MAX_SEGMENTS: usize = 512;

pub fn building_clock(state: &mut PlayerState) -> Option<i64> {
    ext_get_i64(state, CLOCK)
}

/// 初次接管导入档时保留各房间的历史基线，之后在已知状态边界分段积分。
pub fn advance_building(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &BuildingConstants,
    formulas: &HashMap<String, ManufactFormula>,
    trading: &TradingConstants,
    clue: &ClueConstants,
    now: i64,
) -> anyhow::Result<bool> {
    advance_interval(state, package, constants, formulas, trading, clue, now, None)
}

#[allow(clippy::too_many_arguments)]
fn advance_interval(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &BuildingConstants,
    formulas: &HashMap<String, ManufactFormula>,
    trading: &TradingConstants,
    clue: &ClueConstants,
    now: i64,
    wall_now: Option<i64>,
) -> anyhow::Result<bool> {
    let clock = building_clock(state);
    if clock.is_some_and(|last| last >= now) || !state.contains(&["building"]) {
        return Ok(false);
    }
    let mut missing = Vec::new();
    if let Some(rows) = state.object_rows(&["building", "chars"]) {
        for (key, row) in rows {
            if row.get_f64("lastApAddTime").is_none() {
                missing.push(key.clone());
            }
        }
    }
    missing.sort_unstable();
    for key in missing {
        state.set_i64(&["building", "chars", &key, "lastApAddTime"], now)?;
    }
    let track_contacts = crate::clue::tendency_enabled(state);
    let mut cursor = clock.unwrap_or(now);
    let mut before = None;
    let mut recovered = 0;
    for segment in 0..MAX_SEGMENTS {
        let next = if let Some(package) = package.filter(|_| cursor < now) {
            let stop = if crate::trading::production_idle_enabled(state) {
                crate::manufacture::next_stop(state, formulas, cursor)?.unwrap_or(now)
            } else {
                now
            };
            next_skill_boundary(state, cursor, Some(package))
                .map_or(stop, |boundary| boundary.min(stop))
                .min(now)
                .min(next_order_completion(state, trading, cursor).unwrap_or(now))
                .min(
                    crate::clue::next_clue_completion_at(state, package, clue, cursor, wall_now)?
                        .unwrap_or(now),
                )
                .min(super::hire::next_hire_full(state, package, cursor).unwrap_or(now))
        } else {
            now
        };
        // 单段直接使用心情推进的恢复人数。跨段可能反复恢复和消耗，只按首尾净增计数。
        if segment == 0 && next < now && package.is_some() {
            before = state.object_rows(&["building", "chars"]).map(|rows| {
                rows.map(|(key, row)| (key.clone(), row.get_f64("ap").unwrap_or(0.0)))
                    .collect::<Vec<_>>()
            });
        }
        // 区间内先消费旧速率；到边界后更新心情、暖机以及所有相关技能投影。
        let mut slots = state
            .object_keys(&["building", "rooms", "MANUFACTURE"])
            .unwrap_or_default();
        slots.sort_unstable();
        for slot in slots {
            crate::accrue_manufacture(state, formulas, &slot, next)?;
        }
        crate::accrue_trading_with_package(state, trading, package, next)?;
        accrue_training_with_package(state, package, next)?;
        if let Some(package) = package.filter(|_| track_contacts) {
            super::hire::advance_hire(state, package, next)?;
        }
        crate::clue::accrue_meeting_interval(state, package, clue, next, wall_now)?;
        if let Some(package) = package {
            if !track_contacts {
                super::hire::advance_hire(state, package, next)?;
            }
            crate::recycle::advance(state, package, next)?;
        }
        advance_labor(state, constants, next)?;
        recovered = accrue_char_ap(state, next)?.1;
        ext_set_i64(state, CLOCK, next)?;
        accrue_warmup(state, next)?;
        if wall_now.is_none() {
            crate::meeting_board::accrue_info_share(state, package, next)?;
        }
        if let Some(package) = package {
            crate::recompute_char_scales_at(state, Some(package), next)?;
        }
        cursor = next;
        if cursor == now {
            break;
        }
    }
    anyhow::ensure!(cursor == now, "基建时间线超过单次分段上限");
    if wall_now.is_none() {
        if crate::intimacy::favor_bubbles_enabled(state) {
            crate::intimacy::accrue_favor_bubbles(state, package, now)?;
        } else {
            accrue_favor(state, constants, package, now)?;
        }
    }
    if let Some(package) = package {
        if let Some(before) = before {
            recovered = before.into_iter().filter(|(key, ap)| mood(state, key) > *ap).count();
        }
        if recovered > 0 {
            crate::mission::on_recover_char_base_ap(state, package, recovered as i64)?;
        }
    }
    Ok(true)
}

/// Advance facility work on a staged save, then translate the local timer anchors back to
/// the live clock. Account-day effects and shared clue exchange keep real business time.
#[allow(clippy::too_many_arguments)]
pub fn fast_forward_work(
    state: &mut PlayerState,
    package: &Package,
    constants: &BuildingConstants,
    formulas: &HashMap<String, ManufactFormula>,
    trading: &TradingConstants,
    clue: &ClueConstants,
    now: i64,
    seconds: i64,
) -> anyhow::Result<()> {
    anyhow::ensure!(now > 0 && seconds > 0 && building_clock(state) == Some(now), "基建时间基准不一致");
    let target = now.checked_add(seconds).ok_or_else(|| anyhow::anyhow!("基建时间溢出"))?;
    let before = state.fork();
    advance_interval(state, Some(package), constants, formulas, trading, clue, target, Some(now))?;
    let mut before = before;
    for key in state.object_keys(&["building", "chars"]).unwrap_or_default() {
        for field in ["lastApAddTime", "warmupTs"] {
            let path = ["building", "chars", &key, field];
            translate_anchor(state, &mut before, &path, seconds)?;
        }
    }
    for (kind, fields) in [
        ("MANUFACTURE", &["lastUpdateTime"][..]),
        ("TRADING", &["lastUpdateTime"][..]),
        ("TRAINING", &["lastUpdateTime"][..]),
        ("HIRE", &["lastUpdateTime", "completeWorkTime"][..]),
        ("RECYCLE", &["lastUpdateTime", "completeWorkTime"][..]),
        ("MEETING", &["lastUpdateTime"][..]),
    ] {
        for slot in state.object_keys(&["building", "rooms", kind]).unwrap_or_default() {
            for field in fields {
                translate_anchor(
                    state, &mut before, &["building", "rooms", kind, &slot, field], seconds,
                )?;
            }
            if kind == "TRAINING"
                && before.get_i64(&["building", "rooms", "TRAINING", &slot, "trainee", "state"]) == Some(1)
            {
                crate::specialization::translate_training_deadline(state, &slot, seconds)?;
            }
            if kind == "MEETING" {
                translate_meeting(state, &slot, seconds)?;
            }
        }
    }
    translate_anchor(state, &mut before, &["building", "status", "labor", "lastUpdateTime"], seconds)?;
    for slot in state.object_keys(&["building", "roomSlots"]).unwrap_or_default() {
        let path = ["building", "roomSlots", &slot, "completeConstructTime"];
        if state.get_i64(&["building", "roomSlots", &slot, "state"]) == Some(1) {
            if let Some(deadline) = state.get_i64(&path).filter(|&deadline| deadline > now) {
                state.set_i64(&path, deadline.saturating_sub(seconds).max(now))?;
            }
        }
    }
    let tendency_runs = ["clue", "tendencyRuns"];
    if let Some(Value::Object(mut runs)) = ext_get(state, &tendency_runs) {
        for run in runs.values_mut() {
            if let Some(since) = run["since"].as_i64().filter(|&since| since > 0) {
                run["since"] = Value::from(since.saturating_sub(seconds).max(1));
            }
        }
        ext_set(state, &tendency_runs, Value::Object(runs))?;
    }
    ext_set_i64(state, CLOCK, now)?;
    crate::recompute_char_scales_at(state, Some(package), now)?;
    Ok(())
}

fn translate_anchor(
    state: &mut PlayerState,
    before: &mut PlayerState,
    path: &[&str],
    seconds: i64,
) -> anyhow::Result<()> {
    if let Some(value) = state.get_i64(path).filter(|&value| value > 0) {
        if before.get_i64(path) != Some(value) {
            state.set_i64(path, value.saturating_sub(seconds).max(1))?;
        }
    } else if let Some(value) = state.get_f64(path).filter(|&value| value > 0.0) {
        if before.get_f64(path) != Some(value) {
            state.set_f64(path, (value - seconds as f64).max(1.0))?;
        }
    }
    Ok(())
}

fn translate_meeting(
    state: &mut PlayerState,
    slot: &str,
    seconds: i64,
) -> anyhow::Result<()> {
    let path = ["clue", "guaranteeRun", slot];
    if let Some(mut run) = ext_get(state, &path) {
        for field in ["through", "warmup_start"] {
            if let Some(ts) = run[field].as_i64().filter(|&ts| ts > 0) {
                run[field] = Value::from(ts.saturating_sub(seconds).max(1));
            }
        }
        ext_set(state, &path, run)?;
    }
    Ok(())
}

fn mood(state: &mut PlayerState, key: &str) -> f64 {
    state
        .get_f64(&["building", "chars", key, "ap"])
        .unwrap_or(0.0)
}

/// 当前速率下下一次心情状态或暖机档位变化的业务秒。
pub fn next_skill_boundary(
    state: &mut PlayerState,
    cursor: i64,
    package: Option<&Package>,
) -> Option<i64> {
    let mut next =
        package.and_then(|package| crate::recycle::next_boundary(state, package, cursor));
    let mut include = |at: i64| {
        if at > cursor {
            next = Some(next.map_or(at, |prev: i64| prev.min(at)));
        }
    };
    for slot in state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default()
    {
        let room = state
            .get_str(&["building", "roomSlots", &slot, "roomId"])
            .unwrap_or_default();
        if room == "MEETING" {
            if let Some(deadline) =
                state.get_i64(&["building", "rooms", &room, &slot, "infoShare", "ts"])
            {
                include(deadline);
            }
        }
        if room == "TRAINING" {
            let trainee = ["building", "rooms", "TRAINING", slot.as_str(), "trainee"];
            if let Some(trainee) = state
                .get(&trainee)
                .filter(|value| value["state"].as_i64() == Some(1))
            {
                if let (Some(inst), Some(skill)) = (
                    trainee["charInstId"].as_i64(),
                    trainee["targetSkill"].as_i64(),
                ) {
                    if let Some(at) = crate::specialization::read_skill(state, inst, skill)
                        .and_then(|skill| skill["completeUpgradeTime"].as_i64())
                    {
                        include(at);
                    }
                }
            }
        }
        let ids = state.get(&["building", "roomSlots", &slot, "charInstIds"]);
        for inst in ids
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .filter(|id| *id > 0)
        {
            let key = inst.to_string();
            let path = ["building", "chars", key.as_str()];
            let ap = mood(state, &key);
            let scale = state
                .get_f64(&[path[0], path[1], path[2], "changeScale"])
                .unwrap_or(0.0);
            let Some(last) = state.get_f64(&[path[0], path[1], path[2], "lastApAddTime"]) else {
                continue;
            };
            // 固定边界处理失活、常见心情档位与满心情；额外阈值从当前激活技能描述读取。
            let mut thresholds = vec![0, 12, 18, 20, MAX_AP / MOOD_AP_PER_POINT];
            if let (Some(package), Some(char_id)) =
                (package, state.get_str(&["troop", "chars", &key, "charId"]))
            {
                let level = state
                    .get_i64(&["troop", "chars", &key, "level"])
                    .unwrap_or(1);
                let phase = state
                    .get_i64(&["troop", "chars", &key, "evolvePhase"])
                    .unwrap_or(0);
                let buffs = active_buffs_with_slot_selection(
                    package,
                    &char_id,
                    level,
                    phase,
                    &room,
                    ap <= 0.0 && room != "DORMITORY",
                    crate::accrue::building_clock(state).is_some(),
                );
                for buff in buffs {
                    let desc = buff.description.as_str();
                    if buff.buff_id.starts_with("manu_prod_spd_reduce") {
                        let maximum = MAX_AP / MOOD_AP_PER_POINT;
                        if let Some(step) = desc
                            .split_once("每有<@cc.kw>")
                            .and_then(|(_, tail)| tail.split_once('<'))
                            .and_then(|(value, _)| value.parse::<i64>().ok())
                            .filter(|step| (1..=maximum).contains(step))
                        {
                            thresholds
                                .extend((1..maximum).filter(|point| (maximum - point) % step == 0));
                        }
                    }
                    let marker = ["当自身心情大于", "当自身心情处于", "心情<@cc.vup>"]
                        .iter()
                        .filter_map(|marker| desc.find(marker))
                        .min();
                    let Some(marker) = marker else { continue };
                    let tail = &desc[marker..];
                    let tag = ["<@cc.kw>", "<@cc.vup>", "<@cc.vdown>"]
                        .iter()
                        .filter_map(|tag| tail.find(tag).map(|at| (at, *tag)))
                        .min_by_key(|(at, _)| *at);
                    let Some((at, tag)) = tag else { continue };
                    let value = &tail[at + tag.len()..];
                    let Some(end) = value.find('<') else { continue };
                    if let Ok(points) = value[..end].trim().parse::<f64>() {
                        if points.is_finite() && points > 0.0 && points <= 24.0 {
                            thresholds.push(points.round() as i64);
                        }
                    }
                }
            }
            thresholds.sort_unstable();
            thresholds.dedup();
            for points in thresholds {
                let threshold = (points * MOOD_AP_PER_POINT) as f64;
                let delta = if scale < 0.0 && ap > threshold {
                    (ap - threshold) / -scale
                } else if scale > 0.0 && ap < threshold {
                    (threshold - ap) / scale
                } else if scale != 0.0 && ap == threshold && points > 0 && threshold < MAX_AP as f64
                {
                    1.0
                } else {
                    continue;
                };
                let at = (last + delta).ceil() as i64;
                // 直接请求可能已更新这个房间的基线；不把它倒推到游标以前。
                if at > cursor {
                    include(at);
                }
            }
            if ap <= 0.0
                || !matches!(
                    room.as_str(),
                    "MANUFACTURE" | "TRADING" | "POWER" | "MEETING"
                )
            {
                continue;
            }
            let warm = state
                .get_i64(&[path[0], path[1], path[2], "warmupSec"])
                .unwrap_or(0);
            let last = state
                .get_i64(&[path[0], path[1], path[2], "warmupTs"])
                .unwrap_or(cursor);
            // 各房间已有暖机技能在首 12 小时内走完所有整小时档位。
            if (0..12 * 3600).contains(&warm) {
                include(last.saturating_add(3600 - warm % 3600));
            }
        }
    }
    next
}

fn next_order_completion(
    state: &mut PlayerState,
    constants: &TradingConstants,
    cursor: i64,
) -> Option<i64> {
    let mut next = None;
    for slot in state
        .object_keys(&["building", "rooms", "TRADING"])
        .unwrap_or_default()
    {
        let path = ["building", "rooms", "TRADING", slot.as_str()];
        let Some(room) = state.get(&path) else {
            continue;
        };
        if room["state"].as_i64() != Some(1) {
            continue;
        }
        let Some(stock) = room["stock"].as_array() else {
            continue;
        };
        let level = state
            .get_i64(&["building", "roomSlots", &slot, "level"])
            .unwrap_or(1);
        let limit = room["stockLimit"]
            .as_i64()
            .unwrap_or_else(|| constants.order_limit(level))
            .max(1);
        let pending = &room["next"];
        let max = pending["maxPoint"].as_i64().unwrap_or(0);
        if stock.len() as i64 >= limit || max <= 0 {
            continue;
        }
        let point = pending["processPoint"]
            .as_f64()
            .filter(|p| (0.0..=max as f64).contains(p))
            .unwrap_or(max as f64);
        let speed = crate::trading::current_order_rate(
            state,
            &slot,
            room["buff"]["speed"].as_f64().unwrap_or(0.0),
        );
        let last = room["lastUpdateTime"].as_i64().unwrap_or(cursor);
        let at = last
            .saturating_add(crate::room_speed::work_ratio(point, speed).ceil() as i64)
            .max(cursor.saturating_add(1));
        next = Some(next.map_or(at, |prev: i64| prev.min(at)));
    }
    next
}

pub(crate) fn project_labor_speed(state: &mut PlayerState) -> Result<(), RuleError> {
    if !state.contains(&["building", "status", "labor"]) {
        return Ok(());
    }
    let mut slots = state
        .object_keys(&["building", "rooms", "POWER"])
        .unwrap_or_default();
    slots.sort_unstable();
    let mut speed = 0.0;
    for slot in slots {
        let staffed = state
            .get(&["building", "roomSlots", &slot, "charInstIds"])
            .and_then(|ids| {
                ids.as_array()
                    .map(|ids| ids.iter().any(|id| id.as_i64().is_some_and(|id| id > 0)))
            })
            .unwrap_or(false);
        if staffed {
            speed += state
                .get_f64(&["building", "rooms", "POWER", &slot, "buff", "laborSpeed"])
                .unwrap_or(0.0);
        }
    }
    state.set_f64(
        &["building", "status", "labor", "buffSpeed"],
        (speed * LABOR_SPEED_SCALE).round() / LABOR_SPEED_SCALE,
    )?;
    Ok(())
}

fn advance_labor(
    state: &mut PlayerState,
    constants: &BuildingConstants,
    now: i64,
) -> Result<(), RuleError> {
    let base = ["building", "status", "labor"];
    let Some(labor) = state.get(&base).filter(Value::is_object) else {
        return Ok(());
    };
    let last = labor["lastUpdateTime"].as_f64().unwrap_or(now as f64);
    let elapsed = now as f64 - last;
    if elapsed <= 0.0 {
        return Ok(());
    }
    let period = constants.labor_recover_time.max(1) as f64;
    let private = ext_get(state, LABOR_PROGRESS);
    let private_number = private.as_ref().and_then(Value::as_f64);
    let public = labor.get("processPoint");
    let public_point = public.and_then(Value::as_f64).filter(|point| (0.0..period).contains(point));
    let known_anchor = last.is_finite() && last > 0.0;
    // An imported native save can start with only completed base-work seconds.
    // Once the private fraction exists, it alone drives natural recovery.
    let previous = if private.is_none() && known_anchor {
        public_point.unwrap_or(0.0) / period
    } else {
        private_number.unwrap_or(0.0)
    };
    let speed = 1.0 + labor["buffSpeed"].as_f64().unwrap_or(0.0).max(0.0);
    // 用工作秒结算，避免按秒累加 1/周期的误差把整架延迟到满仓消费之后。
    // 仅消除万分位速率网格附近的浮点误差，不截断导入档的额外小数。
    let work = previous * period + elapsed * speed;
    let rounded = (work * LABOR_SPEED_SCALE).round() / LABOR_SPEED_SCALE;
    let work = if (work - rounded).abs() <= 4.0 * f64::EPSILON * period.max(work.abs()) {
        rounded
    } else {
        work
    };
    let whole = (work / period).floor();
    let value = labor["value"].as_i64().unwrap_or(0);
    let limit = labor["maxValue"].as_i64().unwrap_or(value);
    state.set_i64(
        &[base[0], base[1], base[2], "value"],
        value.saturating_add(whole as i64).min(limit),
    )?;
    state.set_i64(&[base[0], base[1], base[2], "lastUpdateTime"], now)?;
    let point = work - whole * period;
    let remainder = point / period;
    ext_set(state, LABOR_PROGRESS, Value::from(remainder))?;
    // This is a public projection at the same anchor, even at full stock.
    // Leave unrecognized imported wire values intact rather than guessing their unit.
    if known_anchor
        && (private.is_none() || private_number.is_some_and(|fraction| (0.0..1.0).contains(&fraction)))
        && (public.is_none() || public_point.is_some())
        && (0.0..1.0).contains(&remainder)
    {
        state.set_f64(&[base[0], base[1], base[2], "processPoint"], point)?;
    }
    Ok(())
}

#[cfg(test)]
mod trade_segment_tests {
    use super::*;
    use serde_json::json;

    fn anchored_two_stations(first_remaining: f64) -> PlayerState {
        let mut state = PlayerState::from_save_str(r#"{"building":{"rooms":{"TRADING":{
          "a":{"state":1,"strategy":"O_GOLD","lastUpdateTime":100,"stockLimit":5,"buff":{"speed":0},"stock":[],"next":{"order":11,"maxPoint":8640,"processPoint":300}},
          "b":{"state":1,"strategy":"O_GOLD","lastUpdateTime":100,"stockLimit":5,"buff":{"speed":0},"stock":[],"next":{"order":12,"maxPoint":8640,"processPoint":300}}
        }}}}"#).unwrap();
        state.set_value(&["building","roomSlots"], json!({"a":{"roomId":"TRADING","level":3},"b":{"roomId":"TRADING","level":3}})).unwrap();
        ext_set_i64(&mut state, CLOCK, 100).unwrap();
        crate::trading::enable_fixed_orders(&mut state, 100).unwrap();
        state.set_value(&["building","rooms","TRADING","a","next","processPoint"], json!(first_remaining)).unwrap();
        state
    }

    #[test]
    fn tied_natural_deadline_completes_both_without_work_on_successors() {
        let mut state = anchored_two_stations(300.0);
        let constants = TradingConstants::default();
        let next = next_order_completion(&mut state, &constants, 100).unwrap();
        assert_eq!(next, 400);
        let result = crate::trading::accrue_trading_with_package(&mut state, &constants, None, next).unwrap();
        assert_eq!(result.orders_generated, 2);
        let mut ids = std::collections::BTreeSet::new();
        for slot in ["a", "b"] {
            let row = state.get(&["building","rooms","TRADING",slot]).unwrap();
            assert_eq!(row["stock"].as_array().unwrap().len(), 1);
            assert_eq!(row["lastUpdateTime"].as_i64(), Some(next));
            assert_eq!(row["next"]["processPoint"].as_f64(), row["next"]["maxPoint"].as_f64());
            ids.insert(row["next"]["order"].as_i64().unwrap());
        }
        assert_eq!(ids, [13, 14].into_iter().collect());
    }

    #[test]
    fn an_unchecked_tiny_imported_remainder_can_backfill_one_second() {
        let mut state = anchored_two_stations(1.0e-16);
        let constants = TradingConstants::default();
        let next = next_order_completion(&mut state, &constants, 100).unwrap();
        assert_eq!(next, 101);
        let result = crate::trading::accrue_trading_with_package(&mut state, &constants, None, next).unwrap();
        assert_eq!(result.orders_generated, 1);
        let row = state.get(&["building","rooms","TRADING","a","next"]).unwrap();
        assert!(row["processPoint"].as_f64().unwrap() < row["maxPoint"].as_f64().unwrap());
    }
}
