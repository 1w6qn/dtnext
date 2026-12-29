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

fn completion_delay(remaining: i64, speed: i64) -> i64 {
    remaining / speed + i64::from(remaining % speed != 0)
}

/// 自有库满后还能搜集一份，完成并滞留时才停止消耗心情。
pub(crate) fn collection_blocked(state: &mut PlayerState, package: &Package, slot: &str) -> RuleResult<bool> {
    let constants = load_clue_constants(package)?;
    Ok(state.get_i64_or_zero(&["building", "rooms", "MEETING", slot, "processPoint"]) >= constants.clue_point_limit
        && state.array_len(&["building", "rooms", "MEETING", slot, "ownStock"])
            .is_some_and(|len| len as i64 >= constants.inventory_limit))
}

/// 当前速率下下一个完成秒。满库时只推进到首条滞留；已有滞留则等空位。
pub fn next_clue_completion(
    state: &mut PlayerState,
    package: &Package,
    constants: &ClueConstants,
    cursor: i64,
) -> RuleResult<Option<i64>> {
    next_clue_completion_at(state, package, constants, cursor, None)
}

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
        let remaining = threshold.saturating_sub(room["processPoint"].i64_or_zero());
        let at = if remaining <= 0 {
            let own_count = room["ownStock"].as_array().map_or(0, Vec::len) as i64;
            if own_count >= constants.inventory_limit {
                continue;
            }
            last
        } else {
            let Some(speed) =
                meeting_speed_at(state, package, &slot, &room, fixed_calendar)?.filter(|speed| *speed > 0)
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
    let enabled_at = ext_get_i64(state, GUARANTEE_ENABLED_AT).filter(|&at| at < now);
    let use_tendency = tendency_enabled(state);
    let earliest_work = ELAPSED_IDLE.enabled_at(state).map(|since| {
        crate::accrue::building_clock(state).unwrap_or(since).max(since)
    });
    for slot_id in slot_keys {
        let old = some_or!(state.get(&["building", "rooms", "MEETING", slot_id.as_str()]), continue);
        let mut room = old.clone();
        outcome.changed |= purge_expired(&mut room, calendar) > 0;
        if refresh_daily_boundary(state, &slot_id, &mut room, constants, calendar)? {
            outcome.changed = true;
        }
        let last = room.field_i64("lastUpdateTime")
            .unwrap_or(now);
        let last = last.max(earliest_work.unwrap_or(last));
        let initial = room["processPoint"].i64_or_zero();
        let held = enabled_at.is_some() && initial >= threshold;
        let speed = meeting_speed_at(state, package, &slot_id, &room, fixed_calendar)?;
        if speed.is_none() && !held {
            // 无干员不搜集，先前完成的滞留线索除外。
            if earliest_work.is_some() && now >= last {
                room["lastUpdateTime"] = json!(now);
            }
            if let Some(at) = enabled_at {
                let mut guarantee = GuaranteeAccrual::load(state, package, &slot_id, at)?;
                guarantee.accrue_to(now);
                outcome.changed |= guarantee.store(state, &slot_id)?;
            }
            if room != old {
                commit_room(state, &slot_id, &old, &room)?;
            }
            continue;
        }
        let rate = speed.unwrap_or(0);
        outcome.speed = rate;
        if now < last && crate::accrue::building_clock(state).is_some() {
            commit_room(state, &slot_id, &old, &room)?;
            continue;
        }
        let mut guarantee = enabled_at
            .map(|at| GuaranteeAccrual::load(state, package, &slot_id, at))
            .transpose()?;
        let mut process = if held {
            // 空位出现的精确时刻不在 room 里；兑现时不补算停工期间的搜集进度。
            threshold
        } else {
            initial.saturating_add(now.saturating_sub(last).max(0).saturating_mul(rate))
        };
        let mut own = take_stock(&mut room, "ownStock");
        let mut produced = 0usize;
        let mut remaining = threshold.saturating_sub(initial);
        while process >= threshold {
            let full = own.len() as i64 >= constants.inventory_limit;
            let completed_at = if held || rate <= 0 {
                now
            } else {
                last.saturating_add(completion_delay(remaining, rate)).min(now)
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
            let draw = stable_serial.map_or((completed_at, salt), |serial| (0, (serial as u64) ^ 0xB17D_0000_517E_0000));
            let weighted = if use_tendency {
                tendency::complete(
                    state, package, constants, &slot_id, &room,
                    (completed_at, fixed_calendar.unwrap_or(completed_at)), draw, faction.as_deref(), (held, full),
                )?
            } else {
                None
            };
            if full {
                process = threshold;
                break;
            }
            process -= threshold;
            remaining = remaining.saturating_add(threshold);
            let (seed_time, salt) = if stable_serial.is_some() { draw } else { (now, salt) };
            let (clue, _, _) = make_clue(
                state, constants, calendar, (seed_time, [salt, salt ^ 0xF0, salt ^ 0x0F]),
                stable_serial, weighted.as_deref().or(faction.as_deref()),
            )?;
            own.push(clue);
            produced += 1;
        }
        room["ownStock"] = Value::Array(own);
        room["processPoint"] = json!(process);
        room["lastUpdateTime"] = json!(now);
        if speed.is_some() {
            room["speed"] = json!(rate);
        }
        if produced > 0 {
            let credit = constants.output_operators_bonus.saturating_mul(produced as i64);
            let pending = room["socialReward"]["search"].i64_or_zero().saturating_add(credit);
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
