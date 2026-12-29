use super::assignment::locked_trainees;
use super::preset::{clear_locked_workers_from_presets, preset_queue_locked};
use super::*;

pub(super) fn count_dorm_entries(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    before: &[i64],
    after: &[i64],
) -> RuleResult {
    let Some(package) = package else { return Ok(()) };
    // 换座视为重新进驻，心情按进驻技能生效前的值判定。
    let count = after.iter().copied().enumerate().filter(|&(seat, inst)| {
        inst > 0 && before.get(seat) != Some(&inst)
            && read_building_ap(state, &inst.to_string()).is_some_and(|ap| ap < FULL_AP as f64)
    }).count() as i64;
    if count > 0 {
        crate::mission::on_recover_char_base_ap(state, package, count)?;
        crate::mission::on_collection_dorm_entry(state, package, now, count)?;
    }
    Ok(())
}

pub(super) fn apply_dorm_entries(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot: &str,
    before: &[i64],
    after: &[i64],
) -> RuleResult<bool> {
    let package = some_or!(package, return Ok(false));
    if before == after {
        return Ok(false);
    }
    let locked_workers = after.iter().zip(locked_rest_seats(state, slot)).enumerate()
        .filter_map(|(seat, (&id, locked))| {
            (locked && id > 0 && before.get(seat) != Some(&id)).then_some(id)
        })
        .collect();
    clear_locked_workers_from_presets(state, &locked_workers)?;
    let path = ["building", "dormEntryOrder", slot];
    let old_order = crate::ext::ext_get(state, &path);
    let retained = |id: i64| {
        id > 0 && after.iter().enumerate().any(|(seat, &next)| {
            next == id && before.get(seat) == Some(&id)
        })
    };
    // 保留未换位干员的进驻顺序；导入档缺少历史时用旧座位顺序作基线。
    let mut order = Vec::with_capacity(after.len());
    for id in old_order.as_ref().and_then(Value::as_array).into_iter().flatten()
        .filter_map(Value::as_i64)
        .chain(before.iter().copied())
        .filter(|&id| retained(id))
    {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    let retained_count = order.len();
    let mut exchanged = false;
    for id in after.iter().copied().filter(|&id| id > 0 && !retained(id)) {
        if order.contains(&id) {
            continue;
        }
        if let Some(&previous) = order.last() {
            exchanged |= crate::mood::exchange_dorm_pair(state, package, id, previous)?;
        }
        order.push(id);
    }
    if order.len() > retained_count {
        crate::mood::lock_dorm_on_entry(state, package, slot, &order, retained_count)?;
    }
    if order.is_empty() {
        crate::ext::ext_remove(state, &path)?;
    } else {
        crate::ext::ext_set(state, &path, serde_json::json!(order))?;
    }
    Ok(exchanged)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestOutcome {
    /// 被从岗位上清下来的占位数（同一干员占多个位置会多次计数）。
    pub removed: usize,
    /// 被安排进宿舍床位的干员数（含满心情让位后的重新入住）。
    pub filled: usize,
    pub changed: bool,
}

pub(super) fn locked_rest_seats(state: &mut PlayerState, slot: &str) -> Vec<bool> {
    match state.get(&["building", "rooms", DORMITORY_ROOM, slot, "lockQueue"]) {
        Some(Value::Array(seats)) => seats.into_iter()
            .map(|seat| seat.as_bool().unwrap_or(seat.i64_or_zero() != 0))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn batch_rest_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<RestOutcome> {
    let native = package.or_internal("自动休整需要内容包")?;
    let modern = super::super::historical::dorm_lock_active(native, now)
        .or_internal("未配置可用的自动休整锁位规则")?;
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    let mut outcome = RestOutcome::default();
    let locked: HashSet<i64> = if crate::specialization::TRAINING_ASSIST.enabled(state) {
        locked_trainees(state).into_iter().map(|lock| lock.inst).collect()
    } else {
        HashSet::new()
    };

    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    if let Some(list) = char_inst_ids {
        let wanted: HashSet<i64> = list
            .iter()
            .copied()
            .filter(|id| *id > 0 && !locked.contains(id))
            .collect();
        if !wanted.is_empty() {
            rooms.sort_unstable_by_key(|room| room.id);
            for room in &mut rooms {
                // 休整只在有替补时腾出满心情床位，显式下班名单也不能预先撤掉住客。
                if modern && room.row.get_str("roomId").as_deref() == Some(DORMITORY_ROOM) {
                    continue;
                }
                outcome.removed += room.clear(state, &wanted, &[])?;
            }
        }
    }

    let occupied: HashSet<_> = rooms.iter().flat_map(RoomSeats::occupied).collect();
    let mut candidates: Vec<(i64, f64)> = state
        .object_keys(&["building", "chars"])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|key| {
            let inst_id: i64 = key.parse().ok()?;
            if inst_id <= 0 || occupied.contains(&inst_id) || locked.contains(&inst_id)
                || !state.contains(&["troop", "chars", &key])
            {
                return None;
            }
            let ap = read_building_ap(state, &key);
            if modern {
                ap.filter(|ap| (0.0..FULL_AP as f64).contains(ap)).map(|ap| (inst_id, ap))
            } else {
                (ap.unwrap_or(0.0) == 0.0).then_some((inst_id, 0.0))
            }
        })
        .collect();
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    if !candidates.is_empty() {
        let mut dorms: Vec<_> = rooms.into_iter()
            .filter(|room| room.row.get_str("roomId").as_deref() == Some(DORMITORY_ROOM))
            .collect();
        if modern {
            let floor_ranks = crate::intimacy::layout_dorm_storey_rank(native)?;
            let comforts = crate::diy::dorm_comforts(state, native)?;
            dorms.sort_by_cached_key(|room| {
                let comfort = comforts[room.id];
                let floor = floor_ranks.get(room.id).copied().unwrap_or(i64::MAX);
                (std::cmp::Reverse(comfort), floor, room.id)
            });
        } else {
            dorms.sort_by(|a, b| b.seats().len().cmp(&a.seats().len()).then(a.id.cmp(b.id)));
        }

        let mut cursor = 0usize;
        for mut room in dorms {
            if cursor >= candidates.len() {
                break;
            }
            let sid = room.id;
            let locked = preset_queue_locked(state, sid);
            let seat_locks = if modern { locked_rest_seats(state, sid) } else { Vec::new() };
            // 新建宿舍与撤空后的 charInstIds 可以是 []，不代表没有空床。
            let level = crate::construction::completed_level(room.row).unwrap_or_default();
            let capacity = some_or!(room_capacity(native, DORMITORY_ROOM, level), continue).max(0) as usize;
            let mut next = room.members();
            next.resize(next.len().max(capacity), -1);
            let start = cursor;
            for (index, id) in next.iter_mut().take(capacity).enumerate() {
                let Some(&(candidate, _)) = candidates.get(cursor) else { break };
                if seat_locks.get(index).copied().unwrap_or(false) {
                    continue;
                }
                if *id <= 0 || (!locked && read_building_ap(state, &id.to_string()).unwrap_or(0.0) >= FULL_AP as f64) {
                    *id = candidate;
                    cursor += 1;
                }
            }
            if cursor != start {
                outcome.filled += cursor - start;
                room.assign(state, package, now, &next, Assignment::Batch)?;
            }
        }
    }

    outcome.changed = outcome.removed > 0 || outcome.filled > 0;
    crate::accrue::refresh_staffing(state, package, now)?;
    Ok(outcome)
}
