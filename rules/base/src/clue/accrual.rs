use super::guarantee::GuaranteeAccrual;
use super::speed::meeting_speed_at;
use super::*;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingAccrual {
    pub clues: usize,
    pub social_point: i64,
    pub speed: i64,
    pub changed: bool,
}

#[derive(Serialize, Deserialize)]
struct CollectionSource {
    completed_at: i64,
    draw: (i64, u64),
    producers: Vec<Value>,
}

fn completion_delay(remaining: i64, speed: i64) -> i64 {
    remaining / speed + i64::from(remaining % speed != 0)
}

pub(crate) const REMAINING_POINTS: ActivationFlag = ActivationFlag(&["clue", "remainingPointsSince"]);

pub fn initialize_collection(
    state: &mut PlayerState, package: &Package, slot: &str, now: i64,
) -> RuleResult {
    let limit = load_clue_constants(package)?.clue_point_limit;
    for (field, value) in [("state", 0), ("speed", 0), ("processPoint", limit), ("lastUpdateTime", now)] {
        state.set_i64(&["building", "rooms", "MEETING", slot, field], value)?;
    }
    REMAINING_POINTS.activate(state, now)
}

pub(crate) fn enable_remaining_points(
    state: &mut PlayerState, package: &Package, now: i64,
) -> RuleResult {
    // 仅已由本服按累计点结算过的存档需要反向换算。原生导入值本来就是剩余点。
    if let Some((slot, room)) = load_meeting(state) {
        let constants = load_clue_constants(package)?;
        let limit = constants.clue_point_limit;
        let points = room.field_i64("processPoint");
        let remaining = match points {
            Some(progress) if ELAPSED_IDLE.enabled(state) => limit - progress.clamp(0, limit),
            Some(0) if room.field_array("ownStock").is_some_and(|stock| stock.len() as i64 >= constants.inventory_limit) => 0,
            Some(remaining) if remaining > 0 => remaining,
            _ => limit,
        };
        state.set_i64(&["building", "rooms", "MEETING", &slot, "processPoint"], remaining)?;
    }
    REMAINING_POINTS.activate(state, now)
}

/// 自有库满后还能搜集一份，完成并滞留时才停止消耗心情。
pub(crate) fn collection_blocked(state: &mut PlayerState, package: &Package, slot: &str) -> RuleResult<bool> {
    let constants = load_clue_constants(package)?;
    Ok(state.get_i64(&["building", "rooms", "MEETING", slot, "processPoint"]) == Some(0)
        && state.array_len(&["building", "rooms", "MEETING", slot, "ownStock"])
            .is_some_and(|len| len as i64 >= constants.inventory_limit))
}

pub(crate) fn refresh_collection(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    now: i64,
) -> RuleResult<Option<(i64, i64)>> {
    let room = state.get(&["building", "rooms", "MEETING", slot]).or_internal("会客室不存在")?;
    let remaining = room.field_i64("processPoint")
        .unwrap_or(load_clue_constants(package)?.clue_point_limit);
    let speed = if remaining > 0 {
        meeting_speed_at(state, package, slot, &room, now)?.unwrap_or(0)
    } else {
        0
    };
    state.set_i64(&["building", "rooms", "MEETING", slot, "speed"], speed)?;
    state.set_i64(&["building", "rooms", "MEETING", slot, "state"], i64::from(speed > 0))?;
    // 实测 completeWorkTime 使用整秒商。实际出产仍需消耗最后不足一秒的剩余点。
    Ok((speed > 0).then(|| {
        let last = room.field_i64("lastUpdateTime").unwrap_or(now);
        (last.saturating_add(remaining / speed), last.saturating_add(completion_delay(remaining, speed)))
    }))
}

/// 当前速率下下一个完成秒。满库时只推进到首条滞留；已有滞留则等空位。
pub(crate) fn next_clue_completion_at(
    state: &mut PlayerState,
    package: &Package,
    constants: &ClueConstants,
    cursor: i64,
    fixed_calendar: Option<i64>,
) -> RuleResult<Option<i64>> {
    let enabled_at = some_or!(ext_get_i64(state, GUARANTEE_ENABLED_AT), return Ok(None));
    if enabled_at > cursor {
        return Ok(None);
    }
    let earliest = some_or!(cursor.checked_add(1), return Ok(None));
    let slots = some_or!(state.object_keys(&["building", "rooms", "MEETING"]).filter(|rooms| !rooms.is_empty()), return Ok(None));
    let threshold = constants.clue_point_limit;
    let mut next = None;
    for slot in slots {
        let room = some_or!(state.get(&["building", "rooms", "MEETING", &slot]), continue);
        let last = room["lastUpdateTime"].as_i64().unwrap_or(cursor);
        let remaining = room.field_i64("processPoint").unwrap_or(threshold);
        let at = if remaining <= 0 {
            let own_count = room["ownStock"].as_array().map_or(0, Vec::len) as i64;
            if own_count >= constants.inventory_limit {
                continue;
            }
            last
        } else {
            let Some(speed) =
                meeting_speed_at(state, package, &slot, &room, fixed_calendar.unwrap_or(cursor))?
                    .filter(|speed| *speed > 0)
            else {
                continue;
            };
            last.saturating_add(completion_delay(remaining, speed))
        }
        .max(earliest);
        next = Some(next.map_or(at, |old: i64| old.min(at)));
    }
    Ok(next)
}

pub(super) fn resume_collection(
    state: &mut PlayerState, package: &Package, constants: &ClueConstants, now: i64,
) -> RuleResult {
    let now = now.max(crate::accrue::building_clock(state).unwrap_or(now));
    let Some((_, room)) = load_meeting(state) else { return Ok(()) };
    if room.field_i64("processPoint") == Some(0)
        && room.field_array("ownStock").is_some_and(|stock| (stock.len() as i64) < constants.inventory_limit)
    {
        accrue_meeting(state, Some(package), constants, now)?;
    }
    crate::accrue::refresh_production(state, Some(package), &[], now)
}

/// 快进跨请求沿用账号的完成序号，满库滞留时保留该次抽取。
fn fast_forward_clue_serial(
    state: &mut PlayerState, slot: &str, held: bool, full: bool,
) -> RuleResult<Option<i64>> {
    let held_key = ["clue", "fastForwardHeldSerial", slot];
    if held {
        let serial = ext_get_i64(state, &held_key);
        if !full {
            crate::ext::ext_remove(state, &held_key)?;
        }
        return Ok(serial);
    }
    let key = ["clue", "fastForwardDrawSerial"];
    let serial = ext_get_i64(state, &key).unwrap_or(0).max(0).checked_add(1).or_internal("线索序号溢出")?;
    ext_set_i64(state, &key, serial)?;
    if full {
        ext_set_i64(state, &held_key, serial)?;
    }
    Ok(Some(serial))
}

pub fn accrue_meeting(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &ClueConstants,
    now: i64,
) -> RuleResult<MeetingAccrual> {
    accrue_meeting_interval(state, package, constants, now, None)
}

pub(crate) fn accrue_meeting_interval(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &ClueConstants,
    now: i64,
    fixed_calendar: Option<i64>,
) -> RuleResult<MeetingAccrual> {
    let calendar = fixed_calendar.unwrap_or(now);
    let mut outcome = MeetingAccrual::default();
    let package = some_or!(package, return Ok(outcome));
    let slot_keys = some_or!(state.object_keys(&["building", "rooms", "MEETING"]).filter(|rooms| !rooms.is_empty()), return Ok(outcome));
    let threshold = constants.clue_point_limit;
    let enabled_at = ext_get_i64(state, GUARANTEE_ENABLED_AT).filter(|&at| at <= now);
    let use_tendency = tendency_enabled(state);
    let earliest_work = ELAPSED_IDLE.enabled_at(state).map(|since| {
        crate::accrue::building_clock(state).unwrap_or(since).max(since)
    });
    for slot_id in slot_keys {
        let old = some_or!(state.get(&["building", "rooms", "MEETING", slot_id.as_str()]), continue);
        let mut room = old.clone();
        outcome.changed |= purge_expired(&mut room, calendar) > 0;
        if refresh_daily_boundary(state, &slot_id, &mut room, constants, calendar)? {
            board::refresh_board_credit(state, &slot_id, package, calendar)?;
            outcome.changed = true;
        }
        let last = room.field_i64("lastUpdateTime")
            .unwrap_or(now);
        let last = last.max(earliest_work.unwrap_or(last));
        let initial = room.field_i64("processPoint").unwrap_or(threshold).clamp(0, threshold);
        let held = initial == 0;
        let speed = meeting_speed_at(state, package, &slot_id, &room, fixed_calendar.unwrap_or(last))?;
        if speed.is_none() && !held {
            // 无干员不搜集，先前完成的滞留线索除外。
            if earliest_work.is_some() && now >= last {
                room["lastUpdateTime"] = json!(now);
            }
            room["state"] = json!(0);
            room["speed"] = json!(0);
            if let Some(at) = enabled_at {
                let mut guarantee = GuaranteeAccrual::load(state, package, &slot_id, at)?;
                guarantee.accrue_to(now);
                outcome.changed |= guarantee.store(state, &slot_id)?;
            }
            if room != old {
                commit_room(state, &slot_id, &old, &room)?;
                outcome.changed = true;
            }
            continue;
        }
        let rate = speed.unwrap_or(0);
        if now < last && crate::accrue::building_clock(state).is_some() {
            commit_room(state, &slot_id, &old, &room)?;
            continue;
        }
        let mut guarantee = enabled_at
            .map(|at| GuaranteeAccrual::load(state, package, &slot_id, at))
            .transpose()?;
        let mut remaining = if held {
            // 空位出现的精确时刻不在 room 里；兑现时不补算停工期间的搜集进度。
            0
        } else {
            initial.saturating_sub(now.saturating_sub(last).max(0).saturating_mul(rate))
        };
        let mut own = take_stock(&mut room, "ownStock");
        let mut produced = 0usize;
        let mut required = initial;
        let source_path = ["clue", "heldSource", slot_id.as_str()];
        while remaining <= 0 {
            let full = own.len() as i64 >= constants.inventory_limit;
            let completed_at = if held || rate <= 0 {
                now
            } else {
                last.saturating_add(completion_delay(required, rate)).min(now)
            };
            let faction = guarantee.as_mut().and_then(|guarantee| {
                // 与 elapsed 的完成边界共用业务秒向上取整，不能用整个 tick 的 AP 给较早的产物。
                guarantee.accrue_to(completed_at);
                guarantee.finish_clue(held, full)
            });
            let salt = 1 + own.len() as u64;
            // 快进完成的线索可能在后续自然结算时才入库。
            let stable_serial = if fixed_calendar.is_some() || (held && !full) {
                fast_forward_clue_serial(state, &slot_id, held, full)?
            } else {
                None
            };
            let mut draw = stable_serial.map_or((completed_at, salt), |serial| (0, (serial as u64) ^ 0xB17D_0000_517E_0000));
            let recorded_at = fixed_calendar.unwrap_or(completed_at);
            let source = if held && !full {
                let saved = ext_read::<CollectionSource>(state, &source_path)?;
                ext_remove(state, &source_path)?;
                if let Some(saved) = &saved {
                    draw = saved.draw;
                }
                saved
            } else {
                None
            };
            let weighted = if use_tendency {
                tendency::complete(
                    state, package, constants, &slot_id, &room,
                    (completed_at, recorded_at), draw, faction.as_deref(), (held, full),
                )?
            } else {
                None
            };
            if full {
                if !held {
                    // 满库滞留时仍显示本次搜集的完成时间，腾位后才开始新的倒计时。
                    room["completeWorkTime"] = json!(fixed_calendar.unwrap_or_else(|| last.saturating_add(required / rate)));
                    let source = CollectionSource {
                        completed_at: recorded_at, draw, producers: clue_producers(state, &slot_id)?,
                    };
                    ext_write(state, &source_path, &source)?;
                }
                remaining = 0;
                break;
            }
            remaining = remaining.saturating_add(threshold);
            required = required.saturating_add(threshold);
            let (created, producers) = match source {
                Some(saved) => (saved.completed_at, saved.producers),
                // 导入档没有生产干员快照，不能把腾位时的新班次记作生产者。
                None if held => (recorded_at, Vec::new()),
                None => (recorded_at, clue_producers(state, &slot_id)?),
            };
            let (seed_time, salt) = draw;
            let clue = make_clue(
                state, constants, created, (seed_time, [salt, salt ^ 0xF0, salt ^ 0x0F]),
                stable_serial, weighted.as_deref().or(faction.as_deref()), producers,
            )?;
            own.push(clue);
            produced += 1;
        }
        room["ownStock"] = Value::Array(own);
        room["processPoint"] = json!(remaining);
        room["lastUpdateTime"] = json!(now);
        outcome.speed = if remaining > 0 { rate } else { 0 };
        room["speed"] = json!(outcome.speed);
        room["state"] = json!(i64::from(outcome.speed > 0));
        if produced > 0 {
            let credit = constants.output_operators_bonus.saturating_mul(produced as i64);
            let pending = pending_credit(&room["socialReward"]["search"], constants.output_operators_bonus)
                .saturating_add(credit);
            room["socialReward"]["search"] = json!(pending);
            outcome.social_point = outcome.social_point.saturating_add(credit);
            outcome.clues += produced;
            outcome.changed = true;
        }
        if room != old {
            commit_room(state, &slot_id, &old, &room)?;
            outcome.changed = true;
        }
        if let Some(mut guarantee) = guarantee {
            guarantee.accrue_to(now);
            outcome.changed |= guarantee.store(state, &slot_id)?;
        }
    }
    Ok(outcome)
}
