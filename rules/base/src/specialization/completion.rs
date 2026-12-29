use super::room::{
    find_room, reset_training_room_waiting, resolve_target, trainee_skill, TrainingRoom,
    SEAT_COMPLETE,
};
use super::{
    finish_training, is_dispersed, next_specialization_level, set_wisdom, trainee_inst,
    trainee_state, training_rooms, training_skill, training_time, training_wisdom_enabled, wisdom,
    wisdom_points, wisdom_profession, SpecCompleteOutcome, SpecReject, TrainingTarget,
};
use dtnext_rules_core::character::{char_row, ProfileRow};
use dtnext_rules_core::prelude::*;

pub fn complete_upgrade_specialization(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
) -> RuleResult<SpecCompleteOutcome> {
    // 领取失败须丢弃本次按需推进的训练进度。
    let mut prepared = state.fork();
    let out = complete_upgrade_specialization_prepared(
        &mut prepared,
        package,
        now,
        char_inst_id,
        target_skill,
    )?;
    if out.applied {
        *state = prepared;
    }
    Ok(out)
}

fn complete_upgrade_specialization_prepared(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
) -> RuleResult<SpecCompleteOutcome> {
    let now = training_time(state, now);
    let mut out = SpecCompleteOutcome::default();
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    } else {
        crate::accrue::accrue_training(state, now)?;
    }
    let Some(rooms) = training_rooms(state) else {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    };
    let derived = find_room(&rooms, char_inst_id, None, false);
    let (target, settled_level) = match completed_target(
        state,
        package,
        derived,
        char_inst_id,
        target_skill,
        &mut out,
    ) {
        Ok(result) => result,
        Err(reason) => {
            out.reject = Some(reason);
            return Ok(out);
        }
    };
    finish_training(state, package, out.char_inst_id, target.edit, settled_level)?;
    reset_training_room_waiting(state, target.room.slot, now)?;
    out.settled_level = settled_level;
    out.wisdom_points = completion_wisdom(state, package, target.room, settled_level)?;
    out.applied = true;
    Ok(out)
}

fn completed_target<'a>(
    state: &mut PlayerState,
    package: &Package,
    derived: Option<TrainingRoom<'a>>,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
    out: &mut SpecCompleteOutcome,
) -> Result<(TrainingTarget<'a>, i64), SpecReject> {
    let (inst, skill_index) = resolve_target(derived, char_inst_id, target_skill)?;
    out.char_inst_id = inst;
    out.target_skill = skill_index;
    let room = derived.ok_or(SpecReject::NoTrainee)?;
    // 官服导入档没有私有训练上限，须以本室待领计划和技能下标为准。
    if trainee_state(room.data) != SEAT_COMPLETE {
        return Err(SpecReject::NoTrainee);
    }
    if trainee_skill(room.data) != Some(skill_index) {
        return Err(SpecReject::NoSkill);
    }
    let operator = char_row(state, inst).ok_or(SpecReject::NoChar)?;
    if operator
        .get_str("charId")
        .is_some_and(|id| crate::special_operator::is_special_operator(package, &id))
    {
        return Err(SpecReject::SpecialOperator);
    }
    let edit = ProfileRow::active(operator)
        .and_then(|profile| profile.edit_skill(skill_index))
        .ok_or(SpecReject::NoSkill)?;
    let level = next_specialization_level(edit.skill()).ok_or(SpecReject::MaxLevel)?;
    Ok((TrainingTarget { room, edit }, level))
}

fn completion_wisdom(
    state: &mut PlayerState,
    package: &Package,
    room: TrainingRoom<'_>,
    settled_level: i64,
) -> RuleResult<i64> {
    // 新记录在实际完训时已结算武道，旧记录仍按领取时的教官累计。
    let trainer = room.trainer(state);
    if training_wisdom_enabled(state) {
        return Ok(wisdom::points(state, trainer));
    }
    if trainer <= 0 || is_dispersed(state, trainer) {
        return Ok(0);
    }
    let (Some(_), Some(cap)) = (
        wisdom_profession(state, package, trainer),
        wisdom::cap(package),
    ) else {
        return Ok(0);
    };
    let next = wisdom_points(room.data)
        .saturating_add(settled_level)
        .min(cap);
    set_wisdom(state, room.slot, next, next >= cap, false, Some(true))?;
    Ok(next)
}

/// 清除已经达到专三却仍挂在待领取状态的旧记录，不重复授予专精或训练奖励。
pub(crate) fn clear_stale_completed_training(
    state: &mut PlayerState,
    slot: &str,
    room: &Value,
    now: i64,
) -> RuleResult<bool> {
    if trainee_state(room) != SEAT_COMPLETE {
        return Ok(false);
    }
    let inst = trainee_inst(room);
    let Some(index) = trainee_skill(room).filter(|index| *index >= 0) else {
        return Ok(false);
    };
    let Some(mut edit) = training_skill(state, inst, index) else {
        return Ok(false);
    };
    let Some(level) = edit
        .skill()
        .field_i64("specializeLevel")
        .filter(|level| *level >= 3)
    else {
        return Ok(false);
    };
    edit.complete(level);
    edit.save(state, inst)?;
    reset_training_room_waiting(state, slot, now)?;
    crate::ext::ext_remove(state, &["building", "trainingMaxPoint", slot])?;
    wisdom::cancel_plan(state, slot)?;
    Ok(true)
}
