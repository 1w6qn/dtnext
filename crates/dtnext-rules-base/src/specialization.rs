mod completion;
mod room;
mod training_reductions;
mod upgrade;

use crate::building_skills::active_buffs_with_slot_selection;
use dtnext_rules_core::character::{
    char_row, ProfileRow, SkillEdit, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use dtnext_rules_core::prelude::*;
use room::{
    is_dispersed, room_chars, trainee_inst, trainee_state, trainer_inst, training_rooms,
    SEAT_TRAINING,
};
use training_reductions::{assistance, wisdom};

pub(crate) use completion::clear_stale_completed_training;
pub use completion::complete_upgrade_specialization;
pub(crate) use room::{
    reconcile_training_staffing, refresh_training_speeds, seat_path, training_deadline,
    translate_training_deadline,
};
pub use upgrade::upgrade_specialization;

pub(crate) use assistance::accrue_assistance;
pub use assistance::TRAINING_ASSIST;
pub(crate) use wisdom::settle_assistance;
pub use wisdom::{enable_training_wisdom, training_wisdom_enabled};

pub use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};

pub const TRAINING_ROOMS_FIELD: &str = "TRAINING";
pub const TRAINING_ROOM_TYPE: &str = "TRAINING";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecCond {
    pub lvl_up_time: i64,
    pub costs: Vec<crate::CharCostItem>,
    pub phase_need: i64,
}

/// 原生客户端只传技能下标。
#[derive(Debug, Clone, Default)]
pub struct UpgradeRequest {
    pub char_inst_id: Option<i64>,
    pub skill_index: Option<i64>,
    pub target_level: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecReject {
    NoTrainee,
    NoChar,
    /// 特勤干员只通过特勤培训提升专精。
    SpecialOperator,
    NoSkill,
    SkillLocked,
    NeedElite,
    NeedSkillLevel,
    MaxLevel,
    TargetLevelMismatch,
    RoomLevelTooLow,
    NoCondition,
    NeedPhase,
    TrainerBusy,
    CannotAfford,
}

impl SpecReject {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoTrainee => "no-trainee",
            Self::NoChar => "no-char",
            Self::SpecialOperator => "special-operator",
            Self::NoSkill => "no-skill",
            Self::SkillLocked => "skill-locked",
            Self::NeedElite => "need-elite",
            Self::NeedSkillLevel => "need-skill-level",
            Self::MaxLevel => "max-level",
            Self::TargetLevelMismatch => "target-level-mismatch",
            Self::RoomLevelTooLow => "room-level-too-low",
            Self::NoCondition => "no-condition",
            Self::NeedPhase => "need-phase",
            Self::TrainerBusy => "trainer-busy",
            Self::CannotAfford => "cannot-afford",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SpecUpgradeOutcome {
    pub applied: bool,
    pub reject: Option<SpecReject>,
    pub char_inst_id: i64,
    pub target_skill: i64,
    pub target_level: i64,
    pub instant: bool,
    pub complete_time: i64,
}

#[derive(Debug, Clone, Default)]
pub struct SpecCompleteOutcome {
    pub applied: bool,
    pub reject: Option<SpecReject>,
    pub char_inst_id: i64,
    pub target_skill: i64,
    pub settled_level: i64,
    pub wisdom_points: i64,
}

pub fn spec_cond(
    package: &Package,
    char_id: &str,
    skill_index: i64,
    target_level: i64,
) -> Option<SpecCond> {
    if skill_index < 0 || !(1..=3).contains(&target_level) {
        return None;
    }
    let record = package
        .record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))?;
    let skills = record.list("Skills")?;
    let skill = skills.table(skill_index as usize)?;
    let data = skill.list("SpecializeLevelUpData")?;
    let entry = data.table((target_level - 1) as usize)?;
    let lvl_up_time = entry.i64("LvlUpTime").filter(|value| *value > 0)?;
    let phase_need = entry.table("UnlockCond")?.enum_value("Phase")?;
    let costs = crate::character::cost_items(package, entry.list("LevelUpCost")?).ok()?;
    Some(SpecCond {
        lvl_up_time,
        costs,
        phase_need,
    })
}

fn has_max_main_skill(package: &Package, char_id: &str, level: i64) -> bool {
    // 主技能升级由基础干员记录控制、不随升变职业切换。第一等级没有升级条目。
    let Some(upgrades) = package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|definition| definition.list("AllSkillLvlup"))
        .filter(|levels| !levels.is_empty())
    else {
        return false;
    };
    usize::try_from(level).is_ok_and(|level| level > upgrades.len())
}

/// 原生学员选择页：看当前职业能否在本级训练室继续专精。
/// 精英化及具体技能的开训条件由 upgrade_specialization 独立校验。
pub(crate) fn can_select_trainee(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    room_level: i64,
) -> bool {
    let Some(operator) = char_row(state, inst) else {
        return false;
    };
    let Some(profile) = ProfileRow::active(operator) else {
        return false;
    };
    if !has_max_main_skill(
        package,
        &profile.base_id,
        operator.get_i64("mainSkillLvl").unwrap_or(0),
    ) {
        return false;
    }
    let char_id = profile.id();
    if crate::special_operator::is_special_operator(package, char_id) {
        return false;
    }
    let Some(definitions) = package
        .record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))
        .and_then(|character| character.list("Skills"))
    else {
        return false;
    };
    profile.skills().is_some_and(|skills| {
        skills.iter().enumerate().any(|(index, skill)| {
            skill.is_object()
                && skill.field_i64("specializeLevel").unwrap_or(0) < room_level
                && definitions
                    .table(index)
                    .and_then(|definition| definition.list("SpecializeLevelUpData"))
                    .is_some_and(|ranks| !ranks.is_empty())
        })
    })
}

struct TrainingTarget<'a> {
    room: room::TrainingRoom<'a>,
    edit: SkillEdit,
}

fn training_time(state: &mut PlayerState, now: i64) -> i64 {
    if TRAINING_ASSIST.enabled(state) {
        now.max(crate::accrue::building_clock(state).unwrap_or(now))
    } else {
        now
    }
}

fn training_skill(state: &mut PlayerState, inst: i64, index: i64) -> Option<SkillEdit> {
    ProfileRow::active(char_row(state, inst)?)?.edit_skill(index)
}

fn next_specialization_level(skill: &Value) -> Option<i64> {
    let level = skill.field_i64("specializeLevel").unwrap_or(0).max(0);
    (level < 3).then(|| level + 1)
}

/// 仅真实升级推进任务。清理已满专精的旧训练记录仍只复位技能状态。
fn finish_training(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    mut edit: SkillEdit,
    target_level: i64,
) -> RuleResult {
    edit.complete(target_level);
    if edit.save(state, inst)? {
        crate::mission::on_upgrade_specialization(state, package, target_level)?;
    }
    Ok(())
}

fn wisdom_profession(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
) -> Option<Option<String>> {
    if inst <= 0 {
        return None;
    }
    let running = crate::accrue::building_clock(state).is_some();
    let troop = char_row(state, inst)?;
    let char_id = troop.get_str("charId")?;
    let buffs = active_buffs_with_slot_selection(
        package,
        &char_id,
        troop.get_i64("level").unwrap_or(0),
        troop.get_i64("evolvePhase").unwrap_or(0),
        TRAINING_ROOM_TYPE,
        false,
        running,
    );
    let buff = buffs
        .iter()
        .find(|buff| buff.buff_id.starts_with("train_spd_bd&reduceTime"))?;
    Some(buff.targets.first().cloned())
}

fn wisdom_points(room: &Value) -> i64 {
    room.get("buff")
        .and_then(|buff| buff.get("reduceTimeBd"))
        .and_then(|bd| bd.get("cnt"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn set_wisdom(
    state: &mut PlayerState,
    slot_id: &str,
    cnt: i64,
    activated: bool,
    reset: bool,
    fulltime: Option<bool>,
) -> RuleResult {
    let path = |field| {
        [
            "building",
            "rooms",
            TRAINING_ROOMS_FIELD,
            slot_id,
            "buff",
            "reduceTimeBd",
            field,
        ]
    };
    state.set_i64(&path("cnt"), cnt)?;
    state.set_value(&path("activated"), Value::from(activated))?;
    state.set_value(&path("reset"), Value::from(reset))?;
    if let Some(fulltime) = fulltime {
        state.set_value(&path("fulltime"), Value::from(fulltime))?;
    }
    Ok(())
}
