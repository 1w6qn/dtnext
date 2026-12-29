use super::assignment::{locked_trainees, tracked_training_conflict, validate_assignment};
use super::preset::{
    apply_preset, pick_for_slot, pick_highest_ap_preset, positional_changes, preset_exclusions,
    preset_limit,
};
use super::*;

pub(super) fn with_current_preset_mood<T>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<(T, bool)>,
) -> RuleResult<T> {
    if package.is_none()
        || !TIMED_AUTO_PRESET.enabled(state)
        || !crate::accrue::building_clock(state).is_some_and(|clock| clock < now)
    {
        return apply(state).map(|(outcome, _)| outcome);
    }
    // 选组和换班都在同一个候选态；没有适用预设时不提交额外结算。
    let mut prepared = state.fork();
    crate::accrue::accrue_building_outputs_to(&mut prepared, package, now)?;
    let (outcome, applied) = apply(&mut prepared)?;
    if applied {
        *state = prepared;
    }
    Ok(outcome)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOutcome {
    /// 排班实际变化的干员数（按槽位逐位比较，缺位与 -1 等价）。
    pub changed_count: usize,
    pub changed_slots: Vec<String>,
    pub auto: bool,
}

pub fn batch_change_work_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<BatchOutcome> {
    let apply = |state: &mut PlayerState| {
        apply_batch_change_work_char(state, package, now, room_slot_id, char_inst_ids)
    };
    if room_slot_id.is_none() || char_inst_ids.is_none() {
        with_current_preset_mood(state, package, now, apply)
    } else {
        apply(state).map(|(outcome, _)| outcome)
    }
}

fn apply_batch_change_work_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<(BatchOutcome, bool)> {
    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    let locked = locked_trainees(state);
    let mut targets = Vec::new();
    match (room_slot_id, char_inst_ids) {
        (None, _) => {
            let mut order = Vec::new();
            let mut excluded = preset_exclusions(state, &rooms, &locked);
            for (index, room) in rooms.iter().enumerate() {
                let Some(kind) = room.row.get_str("roomId") else { continue };
                if kind == DORMITORY_ROOM || package.is_some_and(|pkg| preset_limit(pkg, &kind).is_none()) {
                    continue;
                }
                let mut stationed = room.occupied().peekable();
                if stationed.peek().is_some()
                    && !stationed.any(|id| read_building_ap(state, &id.to_string()).is_some_and(|ap| ap <= 0.0))
                {
                    excluded.extend(room.occupied());
                } else {
                    order.push(index);
                }
            }
            // 全局轮换保留健康班组。跨房预设发生冲突时沿用槽位顺序，后续房间改选可用队列。
            order.sort_unstable_by_key(|&index| rooms[index].id);
            for index in order {
                if let Some(group) = pick_highest_ap_preset(state, &rooms[index], &excluded, package) {
                    excluded.extend(group.iter().copied().filter(|&id| id > 0));
                    targets.push((index, group));
                }
            }
        }
        (Some(sid), Some(list)) => {
            if let Some(index) = rooms.iter().position(|room| room.id == sid) {
                if validate_assignment(state, package, &rooms[index], list).is_ok() {
                    targets.push((index, list.to_vec()));
                }
            } else {
                tracing::warn!(slot = sid, "batchChangeWorkChar: unknown room slot");
            }
        }
        (Some(sid), None) => {
            if let Some(target) = pick_for_slot(state, package, &rooms, &locked, sid) {
                targets.push(target);
            } else {
                tracing::debug!(slot = sid, "batchChangeWorkChar: room has no preset queue");
            }
        }
    }

    targets.retain(|(index, group)| tracked_training_conflict(&locked, rooms[*index].id, group).is_none());
    let mut outcome = BatchOutcome { auto: room_slot_id.is_none(), ..BatchOutcome::default() };
    if targets.is_empty() {
        return Ok((outcome, false));
    }
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    if crate::specialization::TRAINING_ASSIST.enabled(state) {
        let locked = locked_trainees(state);
        targets.retain(|(index, group)| tracked_training_conflict(&locked, rooms[*index].id, group).is_none());
    }
    let originals: Vec<_> = targets.iter().map(|(index, _)| rooms[*index].members()).collect();
    for (index, group) in &targets {
        apply_preset(state, package, now, &mut rooms, *index, group)?;
    }
    let applied = !targets.is_empty();
    for ((index, _), before) in targets.into_iter().zip(originals) {
        let room = &rooms[index];
        let changed = positional_changes(&before, room.seats());
        if changed > 0 {
            outcome.changed_count += changed;
            outcome.changed_slots.push(room.id.to_owned());
        }
    }
    crate::accrue::refresh_staffing(state, package, now)?;
    Ok((outcome, applied))
}
