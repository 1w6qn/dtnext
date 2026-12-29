use super::room::{
    effective_training_speed, find_room, first_training_room, reset_training_room_waiting,
    resolve_target, skill_level_limit, trainee_skill, write_training_start, TrainingRoom, SEAT_COMPLETE,
};
use super::{
    assistance, finish_training, has_max_main_skill, is_dispersed, next_specialization_level,
    set_wisdom, spec_cond, trainee_inst, trainee_state, training_deadline, training_rooms,
    training_time, training_wisdom_enabled, wisdom, wisdom_points, wisdom_profession, SpecCond,
    SpecReject, SpecUpgradeOutcome, TrainingTarget, UpgradeRequest, SEAT_TRAINING, TRAINING_ASSIST,
};
use dtnext_rules_core::character::{char_key, char_profession, char_row, ProfileRow};
use dtnext_rules_core::prelude::*;

pub fn upgrade_specialization(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: &UpgradeRequest,
    instant: bool,
) -> RuleResult<SpecUpgradeOutcome> {
    let event_time = now;
    let mut out = SpecUpgradeOutcome::default();
    let target_skill = request.skill_index.filter(|value| *value >= 0);
    // 自动推导只匹配等待工位，推进基建时间不会改变这些工位的学员。
    let trainee = request.char_inst_id.or_else(|| {
        let rooms = training_rooms(state)?;
        find_room(&rooms, None, target_skill, true).map(|room| trainee_inst(room.data))
    });
    if let Some(inst) = trainee.filter(|&inst| is_special_trainee(state, package, inst)) {
        out.char_inst_id = inst;
        out.reject = Some(SpecReject::SpecialOperator);
        return Ok(out);
    }

    // 先结算在训计划和本次协助时间，再读取下一次训练的减免。
    let now = training_time(state, now);
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(rooms) = training_rooms(state).filter(|rooms| !rooms.is_empty()) else {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    };
    let (target, plan) = match prepare_upgrade(
        state,
        package,
        request,
        &rooms,
        target_skill,
        instant,
        &mut out,
    ) {
        Ok(result) => result,
        Err(reason) => {
            out.reject = Some(reason);
            return Ok(out);
        }
    };

    let room = target.room;
    match plan {
        UpgradePlan::SettlePaid { room_state } => {
            finish_training(
                state,
                package,
                out.char_inst_id,
                target.edit,
                out.target_level,
            )?;
            if TRAINING_ASSIST.enabled(state) && room_state == SEAT_TRAINING {
                assistance::clear(state, room.slot)?;
                if training_wisdom_enabled(state) {
                    wisdom::cancel_plan(state, room.slot)?;
                }
            }
        }
        UpgradePlan::Start { char_id, condition } => {
            crate::character::pay_costs(state, package, event_time, &condition.costs)?;
            let (track_wisdom, trainer) = instant_wisdom(state, package, room, &out, &char_id);
            if trainer.is_none() && !instant {
                out.complete_time = schedule_training(
                    state,
                    package,
                    now,
                    target,
                    &out,
                    condition.lvl_up_time,
                    track_wisdom,
                )?;
                out.applied = true;
                return Ok(out);
            }
            finish_training(
                state,
                package,
                out.char_inst_id,
                target.edit,
                out.target_level,
            )?;
            if let Some(trainer) = trainer {
                if track_wisdom {
                    wisdom::consume(state, package, room.slot, room.data, trainer)?;
                } else {
                    set_wisdom(state, room.slot, 0, false, true, None)?;
                }
            }
        }
    }
    reset_training_room_waiting(state, room.slot, now)?;
    if trainee_state(room.data) == SEAT_TRAINING && crate::accrue::building_clock(state).is_some() {
        crate::recompute_char_scales_at(state, Some(package), now)?;
    }
    out.applied = true;
    out.instant = true;
    out.complete_time = now;
    Ok(out)
}

fn is_special_trainee(state: &mut PlayerState, package: &Package, inst: i64) -> bool {
    state
        .get_str(&["troop", "chars", &char_key(inst), "charId"])
        .is_some_and(|char_id| crate::special_operator::is_special_operator(package, &char_id))
}

enum UpgradePlan {
    SettlePaid {
        room_state: i64,
    },
    Start {
        char_id: String,
        condition: SpecCond,
    },
}

fn prepare_upgrade<'a>(
    state: &mut PlayerState,
    package: &Package,
    request: &UpgradeRequest,
    rooms: &'a Map<String, Value>,
    target_skill: Option<i64>,
    instant: bool,
    out: &mut SpecUpgradeOutcome,
) -> Result<(TrainingTarget<'a>, UpgradePlan), SpecReject> {
    let derived = find_room(rooms, request.char_inst_id, target_skill, true);
    let (inst, skill_index) = resolve_target(derived, request.char_inst_id, target_skill)?;
    out.char_inst_id = inst;
    out.target_skill = skill_index;

    let operator = char_row(state, inst).ok_or(SpecReject::NoChar)?;
    let profile = ProfileRow::active(operator).ok_or(SpecReject::NoChar)?;
    let grade = crate::character::grade(operator);
    let edit = profile.edit_skill(skill_index).ok_or(SpecReject::NoSkill)?;
    let skill = edit.skill();
    if !dtnext_rules_core::character::skill_unlocked(skill) {
        return Err(SpecReject::SkillLocked);
    }
    let target_level = next_specialization_level(skill).ok_or(SpecReject::MaxLevel)?;
    if request
        .target_level
        .is_some_and(|quoted| quoted != target_level)
    {
        return Err(SpecReject::TargetLevelMismatch);
    }
    out.target_level = target_level;
    if grade.0 < 2 {
        return Err(SpecReject::NeedElite);
    }
    if !has_max_main_skill(
        package,
        &profile.base_id,
        operator.get_i64("mainSkillLvl").unwrap_or(0),
    ) {
        return Err(SpecReject::NeedSkillLevel);
    }

    let skill_state = skill.field_i64("state").unwrap_or(0);
    let complete_at = skill.field_i64("completeUpgradeTime").unwrap_or(-1);
    let room = derived
        .or_else(|| first_training_room(rooms))
        .ok_or(SpecReject::NoTrainee)?;
    let room_state = trainee_state(room.data);
    let matching_plan = derived.is_some()
        && trainee_skill(room.data) == Some(skill_index)
        && matches!(room_state, SEAT_TRAINING | SEAT_COMPLETE);
    // 等待模式切换到即时模式时，匹配的旧计划已扣费。
    if instant && matching_plan && skill_state == 1 && complete_at > 0 {
        return Ok((
            TrainingTarget { room, edit },
            UpgradePlan::SettlePaid { room_state },
        ));
    }
    // 单独遗留的技能状态也要阻止再次扣费和重置进度。
    if matches!(room_state, SEAT_TRAINING | SEAT_COMPLETE) || skill_state != 0 || complete_at > 0 {
        return Err(SpecReject::TrainerBusy);
    }

    let condition = spec_cond(package, profile.id(), skill_index, target_level)
        .ok_or(SpecReject::NoCondition)?;
    if grade < condition.required_grade {
        return Err(SpecReject::NeedPhase);
    }
    let char_id = profile.id().to_owned();
    let level = crate::construction::completed_room_level(state, room.slot, super::TRAINING_ROOM_TYPE)
        .filter(|level| *level > 0)
        .ok_or(SpecReject::RoomLevelTooLow)?;
    if target_level > skill_level_limit(package, level).ok_or(SpecReject::NoCondition)? {
        return Err(SpecReject::RoomLevelTooLow);
    }
    if !crate::character::costs_affordable(state, &condition.costs) {
        return Err(SpecReject::CannotAfford);
    }
    Ok((
        TrainingTarget { room, edit },
        UpgradePlan::Start { char_id, condition },
    ))
}

fn instant_wisdom(
    state: &mut PlayerState,
    package: &Package,
    room: TrainingRoom<'_>,
    out: &SpecUpgradeOutcome,
    char_id: &str,
) -> (bool, Option<i64>) {
    let trainer = room.trainer(state);
    let wisdom = if trainer > 0 && !is_dispersed(state, trainer) {
        wisdom_profession(state, package, trainer)
    } else {
        None
    };
    let track_wisdom = training_wisdom_enabled(state);
    if out.target_level != 1 {
        return (track_wisdom, None);
    }
    let (Some(profession), Some(cap)) = (wisdom, wisdom::cap(package)) else {
        return (track_wisdom, None);
    };
    let matches = match profession {
        Some(wanted) => char_profession(package, char_id).is_some_and(|own| own == wanted),
        None => true,
    };
    let full = if track_wisdom {
        assistance::pair(state, room.slot, room.data) == Some((trainer, out.char_inst_id))
            && wisdom::points(state, trainer) >= cap
    } else {
        wisdom_points(room.data) >= cap
    };
    (track_wisdom, (matches && full).then_some(trainer))
}

fn schedule_training(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    target: TrainingTarget<'_>,
    out: &SpecUpgradeOutcome,
    lvl_up_time: i64,
    track_wisdom: bool,
) -> RuleResult<i64> {
    let TrainingTarget { room, mut edit } = target;
    let reduction = training_time_reduction(state, package, room, out.char_inst_id)?;
    let max_point = ((lvl_up_time as f64 * (1.0 - reduction)).round() as i64).max(1);
    let effective_speed = effective_training_speed(state, room.slot).max(0.01);
    let completion_seconds = super::remaining_training_seconds(max_point as f64, 0.0, effective_speed).ceil() as i64;
    let deadline = now.saturating_add(completion_seconds.max(1));
    edit.start(deadline);
    edit.save(state, out.char_inst_id)?;
    write_training_start(
        state,
        room.slot,
        out.char_inst_id,
        out.target_skill,
        now,
        max_point,
    )?;
    if track_wisdom {
        wisdom::start_plan(
            state,
            package,
            room.slot,
            room.data,
            out.char_inst_id,
            out.target_level,
        )?;
    }
    // 速度技能依赖刚写入的训练目标，先刷新再返回完成时刻。
    if crate::accrue::building_clock(state).is_some() {
        crate::recompute_char_scales_at(state, Some(package), now)?;
        return Ok(training_deadline(state, out.char_inst_id, out.target_skill).unwrap_or(deadline));
    }
    Ok(deadline)
}

fn training_time_reduction(
    state: &mut PlayerState,
    package: &Package,
    room: TrainingRoom<'_>,
    trainee: i64,
) -> RuleResult<f64> {
    if TRAINING_ASSIST.enabled(state) {
        return assistance::consume_reduction(state, package, room.slot, room.data, trainee);
    }
    let trainer = room.trainer(state);
    if is_dispersed(state, trainer) {
        return Ok(0.0);
    }
    let Some(rule) = assistance::reduction_for(state, package, trainer, trainee) else {
        return Ok(0.0);
    };
    let key = char_key(trainer);
    let warmup_sec = state.get_i64_or_zero(&["building", "chars", key.as_str(), "warmupSec"]);
    Ok(if warmup_sec >= rule.qualify_seconds {
        rule.fraction
    } else {
        0.0
    })
}
