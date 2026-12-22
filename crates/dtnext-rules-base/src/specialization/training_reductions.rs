//! Training reduction variants share eligibility but keep their own receipts and storage.

pub(super) mod assistance {
    use crate::building_timeline::ActivationFlag;
    use super::super::{is_dispersed, room_chars, trainee_inst, trainer_inst, TRAINING_ROOM_TYPE};
    use crate::building_skills::Operator;
    use dtnext_rules_core::character::{active_profile_ref, char_key, char_object, char_profession};
    use crate::ext::{ext_read, ext_remove, ext_write};
    use dtnext_rules_core::prelude::*;
    use serde::{Deserialize, Serialize};

    pub const TRAINING_ASSIST: ActivationFlag = ActivationFlag(&["building", "trainingAssistSince"]);

    #[derive(Clone, Copy, PartialEq)]
    pub(in super::super) struct Reduction {
        pub qualify_seconds: i64,
        pub fraction: f64,
    }

    fn parse_reduction(description: &str) -> Option<Reduction> {
        let (hours, rest) = description.strip_prefix("进驻训练室单次协助一名干员训练时长达<@cc.vup>")?
            .split_once("</>小时，则该名干员下次训练所需时间<@cc.vup>-")?;
        let percent = rest.strip_suffix("%</>（任意一方离开训练室时，效果消失）")?;
        let digits = |value: &str| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
        if !digits(hours) || !percent.split_once('.').map_or_else(
            || digits(percent), |(whole, fraction)| digits(whole) && digits(fraction),
        ) { return None; }
        let qualify_seconds = hours.parse::<i64>().ok()?.checked_mul(3_600)?;
        let fraction = percent.parse::<f64>().ok()? / 100.0;
        (qualify_seconds > 0 && fraction > 0.0 && fraction <= 1.0)
            .then_some(Reduction { qualify_seconds, fraction })
    }

    pub(in super::super) fn reduction_for(
        state: &mut PlayerState, package: &Package, trainer: i64, trainee: i64,
    ) -> Option<Reduction> {
        if trainer <= 0 { return None; }
        let operator = Operator::read(state, &char_key(trainer))?;
        let buffs = operator.buffs(package, TRAINING_ROOM_TYPE, false, crate::accrue::building_clock(state).is_some());
        let mut candidates = buffs.iter().filter(|buff| buff.family().is("train_spd_reduceTime")).peekable();
        candidates.peek()?;
        let student = char_object(state, trainee)?;
        let profession = char_profession(package, active_profile_ref(&student)?.0)?;
        let mut eligible = candidates.filter(|buff| buff.targets.is_empty() || buff.targets.contains(&profession))
            .map(|buff| parse_reduction(&buff.description));
        let rule = eligible.next()??;
        eligible.all(|other| other == Some(rule)).then_some(rule)
    }

    #[derive(Clone, Copy, Debug, Deserialize, Serialize)]
    struct Assistance {
        trainer: i64,
        trainee: i64,
        seconds: f64,
    }

    fn path(slot: &str) -> [&str; 3] {
        ["building", "trainingAssist", slot]
    }

    pub(in super::super) fn pair(state: &mut PlayerState, slot: &str, room: &Value) -> Option<(i64, i64)> {
        if state
            .get_str(&["building", "roomSlots", slot, "roomId"])
            .as_deref()
            != Some("TRAINING")
        {
            return None;
        }
        let chars = room_chars(state, slot);
        let (trainer, trainee) = (trainer_inst(room, &chars), trainee_inst(room));
        (trainer > 0 && trainee > 0 && chars.starts_with(&[trainer, trainee]))
            .then_some((trainer, trainee))
    }

    pub(in super::super) fn clear(state: &mut PlayerState, slot: &str) -> RuleResult {
        ext_remove(state, &path(slot))?;
        Ok(())
    }

    pub(in super::super) fn invalidate_changed_pair(state: &mut PlayerState, slot: &str, room: &Value) -> RuleResult {
        if let Some(saved) = ext_read::<Assistance>(state, &path(slot))? {
            if pair(state, slot, room) != Some((saved.trainer, saved.trainee)) {
                clear(state, slot)?;
            }
        }
        Ok(())
    }

    /// 只累计实际在训的区间，截到完成点；导入档未知的历史协助不追补。
    pub(crate) fn accrue_assistance(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
        (from, through): (f64, f64),
    ) -> RuleResult {
        let enabled_at = some_or!(TRAINING_ASSIST.enabled_at(state), return Ok(()));
        let elapsed = through - from.max(enabled_at as f64);
        if elapsed <= 0.0 {
            return Ok(());
        }
        let previous = ext_read::<Assistance>(state, &path(slot))?;
        let (trainer, trainee) = some_or!(pair(state, slot, room), return clear(state, slot));
        let same = previous.filter(|saved| (saved.trainer, saved.trainee) == (trainer, trainee));
        let Some(rule) = reduction_for(state, package, trainer, trainee) else { return clear(state, slot) };
        let threshold = rule.qualify_seconds as f64;
        if same.is_some_and(|saved| saved.seconds >= threshold) { return Ok(()); }
        if is_dispersed(state, trainer) { return clear(state, slot); }
        let seconds = (same.map_or(0.0, |saved| saved.seconds) + elapsed).min(threshold);
        let saved = Assistance {
            trainer,
            trainee,
            seconds,
        };
        ext_write(state, &path(slot), &saved)?;
        Ok(())
    }

    pub(in super::super) fn consume_reduction(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
        trainee: i64,
    ) -> RuleResult<f64> {
        let reduction = ext_read::<Assistance>(state, &path(slot))?
            .filter(|saved| saved.trainee == trainee && !is_dispersed(state, saved.trainer)
                && pair(state, slot, room) == Some((saved.trainer, trainee)))
            .and_then(|saved| {
                let rule = reduction_for(state, package, saved.trainer, trainee)?;
                (saved.seconds >= rule.qualify_seconds as f64).then_some(rule.fraction)
            });
        clear(state, slot)?;
        Ok(reduction.unwrap_or(0.0))
    }
}

pub(super) mod wisdom {
    use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
    use super::super::{assistance, is_dispersed, training_rooms, wisdom_points, wisdom_profession};
    use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
    use dtnext_rules_core::prelude::*;

    const ENABLED: &[&str] = &["building", "trainingWisdomSince"];

    pub fn training_wisdom_enabled(state: &mut PlayerState) -> bool {
        ext_get_i64(state, ENABLED).is_some()
    }

    pub fn enable_training_wisdom(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        let Some(cap) = cap(package) else { return Ok(()); };
        ext_set_i64(state, ENABLED, now)?;
        // 旧存档的房间积分只能归到启用时可确认的协助员，不倒推完训资格。
        for (slot, room) in training_rooms(state).into_iter().flatten() {
            if let Some(trainer) = seated_trainer(state, package, &slot, &room) {
                let imported = wisdom_points(&room).clamp(0, cap);
                let carried = points(state, trainer).max(imported);
                set_points(state, trainer, carried)?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn cap(package: &Package) -> Option<i64> {
        package
            .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)
            .and_then(|root| root.i64("TrainingBonusMax"))
            .filter(|v| *v > 0)
    }

    pub(in super::super) fn points(state: &mut PlayerState, trainer: i64) -> i64 {
        ext_get_i64(state, &["building", "trainingWisdom", &trainer.to_string()]).unwrap_or(0)
    }

    fn set_points(state: &mut PlayerState, trainer: i64, points: i64) -> RuleResult {
        ext_set_i64(state, &["building", "trainingWisdom", &trainer.to_string()], points)?;
        Ok(())
    }

    fn seated_trainer(state: &mut PlayerState, package: &Package, slot: &str, room: &Value) -> Option<i64> {
        let trainer = room["trainer"]["charInstId"].as_i64().filter(|id| *id > 0)?;
        let ids = super::super::room_chars(state, slot);
        (ids.first() == Some(&trainer) && wisdom_profession(state, package, trainer).is_some())
            .then_some(trainer)
    }

    fn plan_path(slot: &str) -> [&str; 3] {
        ["building", "trainingWisdomPlan", slot]
    }

    pub(in super::super) fn cancel_plan(state: &mut PlayerState, slot: &str) -> RuleResult {
        ext_remove(state, &plan_path(slot))?;
        Ok(())
    }

    pub(in super::super) fn start_plan(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
        trainee: i64,
        level: i64,
    ) -> RuleResult {
        let eligible = assistance::pair(state, slot, room).filter(|(trainer, student)| {
            *student == trainee
                && !is_dispersed(state, *trainer)
                && wisdom_profession(state, package, *trainer).is_some()
        });
        if let Some((trainer, trainee)) = eligible {
            ext_set(state, &plan_path(slot), json!([trainer, trainee, level]))?;
        } else {
            cancel_plan(state, slot)?;
        }
        Ok(())
    }

    fn qualified(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
        plan: &Value,
    ) -> Option<(i64, i64)> {
        let (trainer, trainee) = assistance::pair(state, slot, room)?;
        let level = plan[2].as_i64().filter(|level| (1..=3).contains(level))?;
        (plan[0].as_i64() == Some(trainer)
            && plan[1].as_i64() == Some(trainee)
            && !is_dispersed(state, trainer)
            && wisdom_profession(state, package, trainer).is_some())
            .then_some((trainer, level))
    }

    pub(in super::super) fn validate_plan(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
    ) -> RuleResult {
        if let Some(plan) = ext_get(state, &plan_path(slot)) {
            if super::super::trainee_state(room) != super::super::SEAT_TRAINING || qualified(state, package, slot, room, &plan).is_none() {
                cancel_plan(state, slot)?;
            }
        }
        Ok(())
    }

    /// 在状态从在训变成待领取前，按本区间的协助者和心情一次性加点。
    pub(crate) fn settle_assistance(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
    ) -> RuleResult {
        if !training_wisdom_enabled(state) {
            return Ok(());
        }
        if let Some(plan) = ext_get(state, &plan_path(slot)) {
            if let (Some((trainer, level)), Some(cap)) = (qualified(state, package, slot, room, &plan), cap(package)) {
                let value = points(state, trainer).saturating_add(level).min(cap);
                set_points(state, trainer, value)?;
            }
            cancel_plan(state, slot)?;
        }
        Ok(())
    }

    pub(in super::super) fn consume(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
        trainer: i64,
    ) -> RuleResult {
        set_points(state, trainer, 0)?;
        project(state, package, slot, room)
    }

    pub(in super::super) fn project(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        room: &Value,
    ) -> RuleResult {
        let trainer = seated_trainer(state, package, slot, room);
        if trainer.is_none() && room["buff"]["reduceTimeBd"].is_null() {
            return Ok(());
        }
        let Some(cap) = cap(package) else { return Ok(()); };
        let count = trainer.map_or(0, |trainer| points(state, trainer).clamp(0, cap));
        let enabled = count >= cap && trainer.is_some_and(|trainer| !is_dispersed(state, trainer));
        let path = |field| ["building", "rooms", "TRAINING", slot, "buff", "reduceTimeBd", field];
        state.set_i64(&path("cnt"), count)?;
        state.set_value(&path("activated"), json!(enabled))?;
        for legacy in ["reset", "fulltime"] {
            state.remove_value(&path(legacy))?;
        }
        Ok(())
    }
}
