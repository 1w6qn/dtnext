//! processPoint 表示本次联络的剩余工作量。

use crate::ext::ext_get_i64;
use crate::room::speed::{round4, stable_points, work_ratio};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::BUILDING_TABLE;

const ROOM: &str = "HIRE";

use super::{HIRE_IDLE_MOOD, HIRE_TIRED_WORK};

struct Contact {
    speed: f64,
    stock: i64,
    cap: i64,
    points: f64,
    remaining: f64,
    staffed: bool,
}

impl Contact {
    fn seconds_until(&self, additional: i64) -> i64 {
        let work = self.remaining + self.points * additional as f64;
        work_ratio(work, self.speed).ceil().max(1.0) as i64
    }
}

/// 联络库满时技能仍由进驻决定，只停止工作消耗。
pub(crate) fn hire_stock_full(state: &mut PlayerState, package: &Package, slot: &str) -> RuleResult<bool> {
    Ok(contact(state, package, slot)?.is_some_and(|contact| contact.stock >= contact.cap))
}

/// 旧导入档可能保留多个办公室。优先消耗进驻房间的库存，空房已完成的联络仍可使用。
pub fn available_hire_refresh(
    state: &mut PlayerState,
    package: &Package,
) -> RuleResult<Option<(String, i64)>> {
    let mut slots = state.object_keys(&["building", "rooms", ROOM]).unwrap_or_default();
    slots.sort_unstable();
    let mut fallback = None;
    for slot in slots {
        let Some(contact) = contact(state, package, &slot)?.filter(|contact| contact.stock > 0) else {
            continue;
        };
        if contact.staffed {
            return Ok(Some((slot, contact.stock)));
        }
        fallback.get_or_insert((slot, contact.stock));
    }
    Ok(fallback)
}

pub(super) fn next_hire_full(
    state: &mut PlayerState,
    package: &Package,
    cursor: i64,
) -> RuleResult<Option<i64>> {
    if !HIRE_IDLE_MOOD.enabled(state) {
        return Ok(None);
    }
    let mut next = None;
    for slot in state.object_keys(&["building", "rooms", ROOM]).unwrap_or_default() {
        let Some(contact) = contact(state, package, &slot)?
            .filter(|contact| contact.staffed && contact.stock < contact.cap)
        else {
            continue;
        };
        let until_full = if crate::clue::tendency::records_contacts(state, &slot)? {
            0
        } else {
            contact.cap - contact.stock - 1
        };
        let last = state
            .get_i64(&["building", "rooms", ROOM, &slot, "lastUpdateTime"])
            .unwrap_or(cursor)
            .max(cursor);
        let at = last.saturating_add(contact.seconds_until(until_full));
        next = Some(next.map_or(at, |old: i64| old.min(at)));
    }
    Ok(next)
}

fn contact(state: &mut PlayerState, package: &Package, slot: &str) -> RuleResult<Option<Contact>> {
    let Some(level) = crate::construction::completed_room_level(state, slot, ROOM)
        .filter(|level| *level > 0) else { return Ok(None) };
    let room = some_or!(state.get(&["building", "rooms", ROOM, slot]), return Ok(None));
    let points = package.root(BUILDING_TABLE)
        .and_then(|root| root.i64("HumanResourceLimit"))
        .filter(|points| *points > 0).or_internal("办公室缺少人脉资源联络点数")? as f64;
    let phase = crate::construction::facility_phase(package, "HireData", level)
        .or_internal("缺少办公室等级配置")?;
    let base_speed = phase.i64("ResSpeed").filter(|speed| *speed > 0)
        .or_internal("办公室缺少联络速度")?;
    let cap = phase.i64("RefreshTimes").filter(|cap| *cap > 0)
        .or_internal("办公室缺少联络次数上限")?;
    let tired_work = HIRE_TIRED_WORK.enabled(state);
    // EMPTY/HIRING 是进驻结果。空房重新进驻时不能再用旧的 EMPTY 阻止开工。
    let staffed = crate::room::room_members(state, slot).any(|inst| {
        tired_work || state.get_f64(&["building", "chars", &inst.to_string(), "ap"]).unwrap_or(1.0) > 0.0
    });
    let bonus = room["buff"]["speed"].as_f64().unwrap_or(0.0);
    let speed = if staffed {
        round4(base_speed as f64 * (1.0 + bonus)).max(1.0)
    } else {
        0.0
    };
    let stock = room["refreshCount"]
        .as_i64()
        .or_else(|| ext_get_i64(state, &["building", "hireRefresh", slot]))
        .unwrap_or(0)
        .max(0);
    let remaining = room["processPoint"]
        .as_f64()
        .filter(|point| *point > 0.0 && *point <= points)
        .unwrap_or(points);
    Ok(Some(Contact {
        speed,
        stock,
        cap,
        points,
        remaining,
        staffed,
    }))
}

pub(crate) fn advance_hire(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    for slot in state
        .object_keys(&["building", "rooms", ROOM])
        .unwrap_or_default()
    {
        let contact = some_or!(contact(state, package, &slot)?, continue);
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
        let work = now.saturating_sub(last) as f64 * contact.speed;
        let excess = stable_points(work - contact.remaining, contact.points.max(work));
        let (stock, remaining) = if excess < 0.0 {
            (contact.stock, -excess)
        } else {
            let extra = work_ratio(excess, contact.points).floor() as i64;
            let stock = contact
                .stock
                .saturating_add(1)
                .saturating_add(extra)
                .min(contact.cap);
            let remaining = if stock == contact.cap {
                contact.points
            } else {
                stable_points(contact.points * (extra + 1) as f64 - excess, contact.points)
            };
            (stock, remaining)
        };
        if stock != contact.stock {
            state.set_i64(&["building", "rooms", ROOM, &slot, "refreshCount"], stock)?;
            crate::clue::tendency::record_contacts(state, package, &slot, stock - contact.stock)?;
        }
        state.set_f64(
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
        let contact = some_or!(contact(state, package, &slot)?, continue);
        let next = if contact.staffed && contact.stock < contact.cap {
            now.saturating_add(contact.seconds_until(0))
        } else {
            -1
        };
        let last = ["building", "rooms", ROOM, &slot, "lastUpdateTime"];
        if state.get_i64_or_zero(&last) <= 0 {
            state.set_i64(&last, now)?;
        }
        state.set_i64(&["building", "rooms", ROOM, &slot, "state"], i64::from(contact.staffed))?;
        state.set_i64(&["building", "rooms", ROOM, &slot, "refreshCount"], contact.stock)?;
        state.set_f64(
            &["building", "rooms", ROOM, &slot, "processPoint"],
            contact.remaining,
        )?;
        state.set_f64(&["building", "rooms", ROOM, &slot, "speed"], contact.speed)?;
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
