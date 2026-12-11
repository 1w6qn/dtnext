//! 人力办公室联络。存档 processPoint 是本次联络剩余工作量，不是累计量。

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

const ROOM: &str = "HIRE";
// 办公室机制：基准 12 小时一次，100 点/秒。ResSpeed 只改变推进速度。
const CONTACT_POINTS: i64 = 12 * 3600 * 100;
const IDLE_MOOD: &[&str] = &["building", "hireIdleMoodSince"];
const TIRED_WORK: &[&str] = &["building", "hireTiredWorkSince"];

pub fn hire_idle_mood_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, IDLE_MOOD).is_some()
}

pub fn enable_hire_idle_mood(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, IDLE_MOOD, now)?;
    Ok(())
}

pub(crate) fn hire_tired_work_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, TIRED_WORK).is_some()
}

pub(crate) fn enable_hire_tired_work(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, TIRED_WORK, now)?;
    Ok(())
}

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

pub(super) fn next_hire_full(
    state: &mut PlayerState,
    package: &Package,
    cursor: i64,
) -> Option<i64> {
    if !hire_idle_mood_enabled(state) {
        return None;
    }
    let mut next = None;
    for slot in state.object_keys(&["building", "rooms", ROOM]).unwrap_or_default() {
        let Some(contact) = contact(state, package, &slot)
            .filter(|contact| contact.staffed && contact.speed > 0 && contact.stock < contact.cap)
        else {
            continue;
        };
        let until_full = if crate::clue::tendency::records_contacts(state, &slot) {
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
    next
}

fn contact(state: &mut PlayerState, package: &Package, slot: &str) -> Option<Contact> {
    let level = state.get_i64(&["building", "roomSlots", slot, "level"])?;
    let phase = package
        .root_record("building_data", "clz_Torappu_BuildingData")?
        .table("HireData")?
        .list("Phases")?
        .table(usize::try_from(level.checked_sub(1)?).ok()?)?;
    let base_speed = phase.i64("ResSpeed").filter(|speed| *speed > 0)?;
    let cap = phase.i64("RefreshTimes").filter(|cap| *cap > 0)?;
    let room = state.get(&["building", "rooms", ROOM, slot])?;
    let tired_work = hire_tired_work_enabled(state);
    let staffed = room["state"].as_i64() == Some(1)
        && state
            .get(&["building", "roomSlots", slot, "charInstIds"])
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .any(|inst| {
                // 涣散只影响本人的效率加成，不会让已进驻工位停工。
                inst > 0
                    && (tired_work
                        || state.get_f64(&["building", "chars", &inst.to_string(), "ap"])
                            .unwrap_or(1.0)
                            > 0.0)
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

pub(crate) fn advance_hire(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for slot in state
        .object_keys(&["building", "rooms", ROOM])
        .unwrap_or_default()
    {
        let Some(contact) = contact(state, package, &slot) else {
            continue;
        };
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

pub(crate) fn refresh_hire_timeline(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for slot in state
        .object_keys(&["building", "rooms", ROOM])
        .unwrap_or_default()
    {
        let Some(contact) = contact(state, package, &slot) else {
            continue;
        };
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
