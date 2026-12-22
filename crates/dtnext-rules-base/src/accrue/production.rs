//! Elapsed work and office capacity use the same accrual boundaries, but separate accumulators.

pub(super) mod elapsed {
    use super::super::{
        accrue_char_ap, accrue_favor, accrue_training_with_package, accrue_warmup, BuildingConstants,
    };
    use crate::clue::ClueConstants;
    use crate::ext::{ext_get, ext_set, ext_set_i64};
    use crate::building_skills::Operator;
    use crate::manufacture::ManufactFormula;
    use crate::mood::{MAX_AP, MOOD_AP_PER_POINT};
    use crate::trading::{next_order_completion, TradingConstants};
    use dtnext_rules_core::prelude::*;
    use std::collections::HashMap;
    use super::super::{building_clock, CLOCK};
    const LABOR_PROGRESS: &[&str] = &["building", "laborProgress"];
    const LABOR_SPEED_SCALE: f64 = 10_000.0;
    // 正常情况下限于房间库存与有限的暖机／心情档；挡住异常导入档造成的无界分段。
    const MAX_SEGMENTS: usize = 512;

    /// 初次接管导入档时保留各房间的历史基线，之后在已知状态边界分段积分。
    pub fn advance_building(
        state: &mut PlayerState,
        package: Option<&Package>,
        constants: Option<&BuildingConstants>,
        formulas: &HashMap<String, ManufactFormula>,
        trading: Option<&TradingConstants>,
        clue: Option<&ClueConstants>,
        now: i64,
    ) -> anyhow::Result<bool> {
        advance_interval(state, package, constants, formulas, trading, clue, now, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn advance_interval(
        state: &mut PlayerState,
        package: Option<&Package>,
        constants: Option<&BuildingConstants>,
        formulas: &HashMap<String, ManufactFormula>,
        trading: Option<&TradingConstants>,
        clue: Option<&ClueConstants>,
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
                let stop = if crate::trading::PRODUCTION_IDLE.enabled(state) {
                    crate::manufacture::next_stop(state, formulas, cursor)?.unwrap_or(now)
                } else {
                    now
                };
                next_skill_boundary(state, cursor, Some(package))
                    .map_or(stop, |boundary| boundary.min(stop))
                    .min(now)
                    .min(trading.and_then(|cfg| next_order_completion(state, cfg, cursor)).unwrap_or(now))
                    .min(
                        if let Some(clue) = clue {
                            crate::clue::next_clue_completion_at(state, package, clue, cursor, wall_now)?
                                .unwrap_or(now)
                        } else { now },
                    )
                    .min(super::super::hire::next_hire_full(state, package, cursor)?.unwrap_or(now))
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
            for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
                crate::accrue_manufacture(state, formulas, &slot, next)?;
            }
            if let Some(trading) = trading {
                crate::accrue_trading_with_package(state, trading, package, next)?;
            }
            accrue_training_with_package(state, package, next)?;
            if let Some(package) = package.filter(|_| track_contacts) {
                super::super::hire::advance_hire(state, package, next)?;
            }
            if let Some(clue) = clue {
                crate::clue::accrue_meeting_interval(state, package, clue, next, wall_now)?;
            }
            if let Some(package) = package {
                if !track_contacts {
                    super::super::hire::advance_hire(state, package, next)?;
                }
                crate::recycle::advance(state, package, next)?;
            }
            if let Some(constants) = constants {
                advance_labor(state, constants, next)?;
            }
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
            } else if let Some(constants) = constants {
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

    /// 快进只平移房间计时，账号日界和共享线索交流仍按真实业务时间结算。
    #[allow(clippy::too_many_arguments)]
    pub fn fast_forward_work(
        state: &mut PlayerState,
        package: &Package,
        constants: Option<&BuildingConstants>,
        formulas: &HashMap<String, ManufactFormula>,
        trading: Option<&TradingConstants>,
        clue: Option<&ClueConstants>,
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
            for inst in crate::room::room_members(state, &slot) {
                let key = inst.to_string();
                let path = ["building", "chars", key.as_str()];
                let ap = mood(state, &key);
                let scale = state
                    .get_f64(&[path[0], path[1], path[2], "changeScale"])
                    .unwrap_or(0.0);
                let last = some_or!(state.get_f64(&[path[0], path[1], path[2], "lastApAddTime"]), continue);
                // 固定边界处理失活、常见心情档位与满心情；额外阈值从当前激活技能描述读取。
                let mut thresholds = vec![0, 12, 18, 20, MAX_AP / MOOD_AP_PER_POINT];
                if let (Some(package), Some(operator)) = (package, Operator::read(state, &key)) {
                    let dispersed = ap <= 0.0 && room != "DORMITORY";
                    let buffs = operator.buffs(package, &room, dispersed, building_clock(state).is_some());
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
                let warm = state.get_i64_or_zero(&[path[0], path[1], path[2], "warmupSec"]);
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

    pub(crate) fn project_labor_speed(state: &mut PlayerState) -> RuleResult {
        if !state.contains(&["building", "status", "labor"]) {
            return Ok(());
        }
        let mut speed = 0.0;
        for slot in state.object_keys(&["building", "rooms", "POWER"]).unwrap_or_default() {
            if crate::room::room_members(state, &slot).next().is_some() {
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

    fn advance_labor(state: &mut PlayerState, constants: &BuildingConstants, now: i64) -> RuleResult {
        let base = ["building", "status", "labor"];
        let labor = some_or!(state.get(&base).filter(Value::is_object), return Ok(()));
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
        // 原生存档可能只有已完成的基础工时，建立私有小数进度后以它为准。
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
        let value = labor["value"].i64_or_zero();
        let limit = labor["maxValue"].as_i64().unwrap_or(value);
        state.set_i64(
            &[base[0], base[1], base[2], "value"],
            value.saturating_add(whole as i64).min(limit),
        )?;
        state.set_i64(&[base[0], base[1], base[2], "lastUpdateTime"], now)?;
        let point = work - whole * period;
        let remainder = point / period;
        ext_set(state, LABOR_PROGRESS, Value::from(remainder))?;
        // 满库也要投影同一时刻的进度，单位不明的导入值保持原样。
        if known_anchor
            && (private.is_none() || private_number.is_some_and(|fraction| (0.0..1.0).contains(&fraction)))
            && (public.is_none() || public_point.is_some())
            && (0.0..1.0).contains(&remainder)
        {
            state.set_f64(&[base[0], base[1], base[2], "processPoint"], point)?;
        }
        Ok(())
    }
}

pub(super) mod hire {
    //! processPoint 表示本次联络的剩余工作量。

    use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
    use crate::ext::ext_get_i64;
    use dtnext_rules_core::prelude::*;

    const ROOM: &str = "HIRE";
    // 办公室机制：基准 12 小时一次，100 点/秒。ResSpeed 只改变推进速度。
    const CONTACT_POINTS: i64 = 12 * 3600 * 100;

    use super::super::{HIRE_IDLE_MOOD, HIRE_TIRED_WORK};

    struct Contact {
        speed: i64,
        stock: i64,
        cap: i64,
        remaining: i64,
        staffed: bool,
    }

    /// 联络库满时技能仍由进驻决定，只停止工作消耗。
    pub(crate) fn hire_stock_full(state: &mut PlayerState, package: &Package, slot: &str) -> bool {
        contact(state, package, slot).is_some_and(|contact| contact.stock >= contact.cap)
    }

    pub(in super::super) fn next_hire_full(
        state: &mut PlayerState,
        package: &Package,
        cursor: i64,
    ) -> RuleResult<Option<i64>> {
        if !HIRE_IDLE_MOOD.enabled(state) {
            return Ok(None);
        }
        let mut next = None;
        for slot in state.object_keys(&["building", "rooms", ROOM]).unwrap_or_default() {
            let Some(contact) = contact(state, package, &slot)
                .filter(|contact| contact.staffed && contact.speed > 0 && contact.stock < contact.cap)
            else {
                continue;
            };
            let until_full = if crate::clue::tendency::records_contacts(state, &slot)? {
                0
            } else {
                contact.cap - contact.stock - 1
            };
            let work = until_full
                .saturating_mul(CONTACT_POINTS)
                .saturating_add(contact.remaining);
            let last = state
                .get_i64(&["building", "rooms", ROOM, &slot, "lastUpdateTime"])
                .unwrap_or(cursor)
                .max(cursor);
            let at = last.saturating_add((work - 1) / contact.speed + 1);
            next = Some(next.map_or(at, |old: i64| old.min(at)));
        }
        Ok(next)
    }

    fn contact(state: &mut PlayerState, package: &Package, slot: &str) -> Option<Contact> {
        let level = state.get_i64(&["building", "roomSlots", slot, "level"])?;
        let phase = package
            .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
            .table("HireData")?
            .list("Phases")?
            .table(usize::try_from(level.checked_sub(1)?).ok()?)?;
        let base_speed = phase.i64("ResSpeed").filter(|speed| *speed > 0)?;
        let cap = phase.i64("RefreshTimes").filter(|cap| *cap > 0)?;
        let room = state.get(&["building", "rooms", ROOM, slot])?;
        let tired_work = HIRE_TIRED_WORK.enabled(state);
        let staffed = room["state"].as_i64() == Some(1)
            && crate::room::room_members(state, slot).any(|inst| {
                // 涣散只影响本人的效率加成，不会让已进驻工位停工。
                tired_work || state.get_f64(&["building", "chars", &inst.to_string(), "ap"]).unwrap_or(1.0) > 0.0
            });
        let bonus = room["buff"]["speed"].as_f64().unwrap_or(0.0);
        let speed = if staffed {
            (base_speed as f64 * (1.0 + bonus)).round().max(1.0) as i64
        } else {
            0
        };
        let stock = room["refreshCount"]
            .as_i64()
            .or_else(|| ext_get_i64(state, &["building", "hireRefresh", slot]))
            .unwrap_or(0)
            .max(0);
        let remaining = room["processPoint"]
            .as_i64()
            .filter(|point| (1..=CONTACT_POINTS).contains(point))
            .unwrap_or(CONTACT_POINTS);
        Some(Contact {
            speed,
            stock,
            cap,
            remaining,
            staffed,
        })
    }

    pub(crate) fn advance_hire(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        for slot in state
            .object_keys(&["building", "rooms", ROOM])
            .unwrap_or_default()
        {
            let contact = some_or!(contact(state, package, &slot), continue);
            let last_path = ["building", "rooms", ROOM, &slot, "lastUpdateTime"];
            let last = state
                .get_i64(&last_path)
                .filter(|last| *last > 0)
                .unwrap_or(now);
            if now < last {
                continue;
            }
            // 空房或库存已满也必须消费时间；扣掉一次库存后从当前时刻恢复。
            state.set_i64(&last_path, now)?;
            if now == last || !contact.staffed || contact.stock >= contact.cap {
                continue;
            }
            let work = now.saturating_sub(last).saturating_mul(contact.speed);
            let (stock, remaining) = if work < contact.remaining {
                (contact.stock, contact.remaining - work)
            } else {
                let excess = work - contact.remaining;
                let stock = contact
                    .stock
                    .saturating_add(1 + excess / CONTACT_POINTS)
                    .min(contact.cap);
                let remaining = if stock == contact.cap {
                    CONTACT_POINTS
                } else {
                    CONTACT_POINTS - excess % CONTACT_POINTS
                };
                (stock, remaining)
            };
            if stock != contact.stock {
                state.set_i64(&["building", "rooms", ROOM, &slot, "refreshCount"], stock)?;
                crate::clue::tendency::record_contacts(state, package, &slot, stock - contact.stock)?;
            }
            state.set_i64(
                &["building", "rooms", ROOM, &slot, "processPoint"],
                remaining,
            )?;
        }
        Ok(())
    }

    pub fn refresh_hire_timeline(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        for slot in state
            .object_keys(&["building", "rooms", ROOM])
            .unwrap_or_default()
        {
            let contact = some_or!(contact(state, package, &slot), continue);
            let next = if contact.staffed && contact.stock < contact.cap {
                let seconds = (contact.remaining - 1) / contact.speed + 1;
                now.saturating_add(seconds)
            } else {
                -1
            };
            state.set_i64(
                &["building", "rooms", ROOM, &slot, "processPoint"],
                contact.remaining,
            )?;
            state.set_i64(&["building", "rooms", ROOM, &slot, "speed"], contact.speed)?;
            state.set_i64(
                &["building", "rooms", ROOM, &slot, "completeWorkTime"],
                next,
            )?;
            if next > now {
                let event = state
                    .get_i64(&["event", "building"])
                    .filter(|event| *event > now);
                if event.is_none_or(|event| next < event) {
                    state.set_i64(&["event", "building"], next)?;
                }
            }
        }
        Ok(())
    }
}
