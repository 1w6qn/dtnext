//! 客户端直接读取 trainee.charInstId，空位也必须保留 trainee 对象。
//! 训练室按标量字段写入，避免整条记录成为不可按子路径更新的 Raw 叶子。

use dtnext_rules_core::character::{CHAR_PATCH_TABLE, profession_from_mask, PATCH_CHARS_CONTAINER};
use serde_json::{Map, Value};

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::building_skills::active_buffs_with_slot_selection;
use crate::RuleError;

mod assistance;
mod wisdom;
pub use assistance::{enable_training_assist, training_assist_enabled};
pub(crate) use assistance::accrue_assistance;
pub use wisdom::{enable_training_wisdom, training_wisdom_enabled};
pub(crate) use wisdom::settle_assistance;

pub use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, PROFESSION_ENUM};

pub fn char_profession(package: &Package, char_id: &str, bit_mask: bool) -> Option<String> {
    let record = package
        .record(CHAR_PATCH_TABLE, "PatchChars", char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))?;
    let value = record.i64("Profession").unwrap_or(0);
    let name = if bit_mask {
        profession_from_mask(package, value)
    } else {
        package.enum_name(PROFESSION_ENUM, value)
    };
    name.map(str::to_string)
}

pub const TRAINING_ROOMS_FIELD: &str = "TRAINING";
pub const TRAINING_ROOM_TYPE: &str = "TRAINING";

/// 武道（train_spd_bd&reduceTime）累计上限（官方 gamedata_const：3 点）。
pub const WISDOM_CAP: i64 = 3;
const DEFAULT_ROOM_LEVEL: i64 = 3;
/// 专精基础训练时长兜底（官方专一 8 小时）。
const DEFAULT_LVL_UP_TIME: i64 = 28800;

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
    let lvl_up_time = entry
        .i64("LvlUpTime")
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_LVL_UP_TIME);
    let phase_need = entry
        .table("UnlockCond")
        .and_then(|cond| cond.i64("Phase"))
        .unwrap_or(0)
        .max(0);
    let costs = entry.list("LevelUpCost").into_iter()
        .flat_map(|list| crate::character::cost_items(package, list)).collect();
    Some(SpecCond {
        lvl_up_time,
        costs,
        phase_need,
    })
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

fn char_key(inst: i64) -> String {
    inst.to_string()
}

fn has_max_main_skill(package: &Package, operator: &Map<String, Value>) -> bool {
    let Some(char_id) = operator.get("charId").and_then(Value::as_str) else {
        return false;
    };
    // 主技能升级由基础干员记录控制、不随升变职业切换。第一等级没有升级条目。
    let Some(upgrades) = package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|definition| definition.list("AllSkillLvlup"))
        .filter(|levels| !levels.is_empty())
    else {
        return false;
    };
    usize::try_from(crate::character::char_i64(operator, "mainSkillLvl").unwrap_or(0))
        .is_ok_and(|level| level > upgrades.len())
}

/// 原生学员选择页：看当前职业能否在本级训练室继续专精。
/// 精英化及具体技能的开训条件由 upgrade_specialization 独立校验。
pub(crate) fn can_select_trainee(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    room_level: i64,
) -> bool {
    let Some(operator) = crate::character::char_object(state, inst) else {
        return false;
    };
    if !has_max_main_skill(package, &operator) {
        return false;
    }
    let Some((char_id, _, profile)) = crate::character::active_profile(&operator) else {
        return false;
    };
    if crate::special_operator::is_special_operator(package, &char_id) {
        return false;
    }
    let Some(definitions) = package
        .record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, &char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id))
        .and_then(|character| character.list("Skills"))
    else {
        return false;
    };
    profile.get("skills").and_then(Value::as_array).is_some_and(|skills| {
        skills.iter().enumerate().any(|(index, skill)| {
            skill.is_object()
                && skill.get("specializeLevel").and_then(Value::as_i64).unwrap_or(0) < room_level
                && definitions.table(index)
                    .and_then(|definition| definition.list("SpecializeLevelUpData"))
                    .is_some_and(|ranks| !ranks.is_empty())
        })
    })
}

fn is_special_trainee(state: &mut PlayerState, package: &Package, inst: i64) -> bool {
    state
        .get_str(&["troop", "chars", &char_key(inst), "charId"])
        .is_some_and(|char_id| crate::special_operator::is_special_operator(package, &char_id))
}

fn path_refs(segments: &[String]) -> Vec<&str> {
    segments.iter().map(String::as_str).collect()
}

fn set_scalar(
    state: &mut PlayerState,
    segments: &[String],
    value: Value,
) -> Result<bool, RuleError> {
    Ok(state.set_value(&path_refs(segments), value)?)
}

fn training_rooms(state: &mut PlayerState) -> Option<Map<String, Value>> {
    state
        .get(&["building", "rooms", TRAINING_ROOMS_FIELD])?
        .as_object()
        .cloned()
}

fn room_trainee(room: &Value) -> Option<&Map<String, Value>> {
    room.get("trainee").and_then(Value::as_object)
}

fn trainee_inst(room: &Value) -> i64 {
    room_trainee(room)
        .and_then(|trainee| trainee.get("charInstId"))
        .and_then(Value::as_i64)
        .unwrap_or(-1)
}

fn trainee_state(room: &Value) -> i64 {
    room_trainee(room)
        .and_then(|trainee| trainee.get("state"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn find_room<'a>(
    rooms: &'a Map<String, Value>,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
    waiting_only: bool,
) -> Option<(&'a String, &'a Value)> {
    let mut keys: Vec<&String> = rooms.keys().collect();
    keys.sort();
    for key in keys {
        let Some(room) = rooms.get(key) else {
            continue;
        };
        let inst = trainee_inst(room);
        if inst <= 0 {
            continue;
        }
        if let Some(wanted) = char_inst_id {
            if inst == wanted {
                return Some((key, room));
            }
            continue;
        }
        if waiting_only && trainee_state(room) != 3 {
            continue;
        }
        let stored = room_trainee(room)
            .and_then(|trainee| trainee.get("targetSkill"))
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        if let Some(wanted) = target_skill {
            if stored != -1 && stored != wanted {
                continue;
            }
        }
        return Some((key, room));
    }
    None
}

fn room_level(state: &mut PlayerState, slot_id: &str) -> i64 {
    state
        .get_i64(&["building", "roomSlots", slot_id, "level"])
        .unwrap_or(DEFAULT_ROOM_LEVEL)
}

fn room_chars(state: &mut PlayerState, slot_id: &str) -> Vec<i64> {
    state
        .get(&["building", "roomSlots", slot_id, "charInstIds"])
        .and_then(|value| {
            value
                .as_array()
                .map(|list| list.iter().filter_map(Value::as_i64).collect::<Vec<i64>>())
        })
        .unwrap_or_default()
}

fn trainer_inst(room: &Value, slot_chars: &[i64]) -> i64 {
    let from_room = room
        .get("trainer")
        .and_then(|trainer| trainer.get("charInstId"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if from_room > 0 {
        from_room
    } else {
        slot_chars.first().copied().unwrap_or(-1)
    }
}

/// 教官 `train_spd_reduceTime`：同一学员单次协助满 5 小时，下一次减半。
fn training_time_reduction(
    state: &mut PlayerState,
    package: &Package,
    room: &Value,
    slot_id: &str,
    trainee: i64,
) -> Result<f64, RuleError> {
    if training_assist_enabled(state) {
        return assistance::consume_reduction(state, package, slot_id, room, trainee);
    }
    let slot_chars = room_chars(state, slot_id);
    let trainer = trainer_inst(room, &slot_chars);
    if !has_time_reduction(state, package, trainer) {
        return Ok(0.0);
    }
    let key = char_key(trainer);
    let warmup_sec = state
        .get_i64(&["building", "chars", key.as_str(), "warmupSec"])
        .unwrap_or(0);
    Ok(if warmup_sec >= 5 * 3600 { 0.5 } else { 0.0 })
}

fn has_time_reduction(state: &mut PlayerState, package: &Package, trainer: i64) -> bool {
    if trainer <= 0 || is_dispersed(state, trainer) {
        return false;
    }
    let key = char_key(trainer);
    let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
        return false;
    };
    let level = state
        .get_i64(&["troop", "chars", key.as_str(), "level"])
        .unwrap_or(1);
    let phase = state
        .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
        .unwrap_or(0);
    active_buffs_with_slot_selection(
        package,
        &char_id,
        level,
        phase,
        TRAINING_ROOM_TYPE,
        false,
        crate::accrue::building_clock(state).is_some(),
    )
    .iter()
    .any(|buff| buff.buff_id.starts_with("train_spd_reduceTime"))
}

fn is_dispersed(state: &mut PlayerState, inst: i64) -> bool {
    let key = char_key(inst);
    state
        .get(&["building", "chars", key.as_str(), "ap"])
        .and_then(|value| number(&value))
        .is_some_and(|ap| ap <= 0.0)
}

fn wisdom_profession(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
) -> Option<Option<String>> {
    if inst <= 0 {
        return None;
    }
    let key = char_key(inst);
    let troop = state.get(&["troop", "chars", key.as_str()])?;
    let troop = troop.as_object()?;
    let char_id = troop.get("charId").and_then(Value::as_str)?;
    let level = troop.get("level").and_then(Value::as_i64).unwrap_or(0);
    let evolve = troop
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let buffs = active_buffs_with_slot_selection(
        package,
        char_id,
        level,
        evolve,
        TRAINING_ROOM_TYPE,
        false,
        crate::accrue::building_clock(state).is_some(),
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
) -> Result<(), RuleError> {
    let base = vec![
        "building".to_string(),
        "rooms".to_string(),
        TRAINING_ROOMS_FIELD.to_string(),
        slot_id.to_string(),
        "buff".to_string(),
        "reduceTimeBd".to_string(),
    ];
    let mut cnt_path = base.clone();
    cnt_path.push("cnt".to_string());
    set_scalar(state, &cnt_path, Value::from(cnt))?;
    let mut activated_path = base.clone();
    activated_path.push("activated".to_string());
    set_scalar(state, &activated_path, Value::from(activated))?;
    let mut reset_path = base.clone();
    reset_path.push("reset".to_string());
    set_scalar(state, &reset_path, Value::from(reset))?;
    if let Some(fulltime) = fulltime {
        let mut fulltime_path = base;
        fulltime_path.push("fulltime".to_string());
        set_scalar(state, &fulltime_path, Value::from(fulltime))?;
    }
    Ok(())
}

fn reset_trainee_waiting(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: i64,
    now: i64,
) -> Result<(), RuleError> {
    let base = vec![
        "building".to_string(),
        "rooms".to_string(),
        TRAINING_ROOMS_FIELD.to_string(),
        slot_id.to_string(),
    ];
    let mut trainee_state = base.clone();
    trainee_state.extend(["trainee".to_string(), "state".to_string()]);
    set_scalar(state, &trainee_state, Value::from(3))?;
    let mut trainee_target = base.clone();
    trainee_target.extend(["trainee".to_string(), "targetSkill".to_string()]);
    set_scalar(state, &trainee_target, Value::from(-1))?;
    // 训练的干员应与 trainee 一致才复位教官（防御：越界目标不破坏别人在训）。
    let mut trainer_state = base.clone();
    trainer_state.extend(["trainer".to_string(), "state".to_string()]);
    set_scalar(state, &trainer_state, Value::from(3))?;
    let mut last_update = base;
    last_update.push("lastUpdateTime".to_string());
    set_scalar(state, &last_update, Value::from(now))?;
    let _ = char_inst_id;
    Ok(())
}

/// 清除已经达到专三却仍挂在待领取状态的旧记录，不重复授予专精或训练奖励。
pub(crate) fn clear_stale_completed_training(
    state: &mut PlayerState,
    slot: &str,
    room: &Value,
    now: i64,
) -> Result<bool, RuleError> {
    if trainee_state(room) != 2 {
        return Ok(false);
    }
    let inst = trainee_inst(room);
    let target = room_trainee(room).and_then(|t| t.get("targetSkill")).and_then(Value::as_i64);
    let Some(index) = target.filter(|index| *index >= 0) else { return Ok(false) };
    let Some(level) = read_skill(state, inst, index)
        .and_then(|skill| skill.get("specializeLevel").and_then(Value::as_i64))
        .filter(|level| *level >= 3) else { return Ok(false) };
    settle_skill(state, inst, index, level)?;
    reset_trainee_waiting(state, slot, inst, now)?;
    crate::ext::ext_remove(state, &["building", "trainingMaxPoint", slot])?;
    wisdom::cancel_plan(state, slot)?;
    Ok(true)
}

pub(crate) fn read_skill(state: &mut PlayerState, inst: i64, index: i64) -> Option<Value> {
    let char = crate::character::char_object(state, inst)?;
    let (_, _, profile) = crate::character::active_profile(&char)?;
    let list = profile.get("skills")?.as_array()?;
    list.get(index as usize).cloned()
}

/// Translate only the active room's skill deadline, not other troop timestamps.
pub(crate) fn translate_training_deadline(
    state: &mut PlayerState,
    slot: &str,
    seconds: i64,
) -> Result<(), RuleError> {
    let Some(room) = state.get(&["building", "rooms", "TRAINING", slot]) else {
        return Ok(());
    };
    if !matches!(trainee_state(&room), 1 | 2) {
        return Ok(());
    }
    let inst = trainee_inst(&room);
    let Some(index) = room_trainee(&room)
        .and_then(|t| t.get("targetSkill"))
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
    else {
        return Ok(());
    };
    let Some(char) = crate::character::char_object(state, inst) else { return Ok(()) };
    let Some((_, template, profile)) = crate::character::active_profile(&char) else {
        return Ok(());
    };
    let Some(mut skills) = profile.get("skills").cloned() else { return Ok(()) };
    if let Some(skill) = skills.as_array_mut().and_then(|skills| skills.get_mut(index)) {
        if let Some(ts) = skill["completeUpgradeTime"].as_i64().filter(|&ts| ts > 0) {
            skill["completeUpgradeTime"] = Value::from(ts.saturating_sub(seconds).max(1));
            crate::character::set_profile_value(state, inst, &char, template.as_deref(), "skills", skills)?;
        }
    }
    Ok(())
}

fn write_skill(
    state: &mut PlayerState,
    inst: i64,
    index: i64,
    now: i64,
    training_seconds: Option<i64>,
) -> Result<bool, RuleError> {
    let Some(char) = crate::character::char_object(state, inst) else {
        return Ok(false);
    };
    let Some((_, template, profile)) = crate::character::active_profile(&char) else {
        return Ok(false);
    };
    let Some(mut skills) = profile.get("skills").cloned() else {
        return Ok(false);
    };
    let Some(list) = skills.as_array_mut() else {
        return Ok(false);
    };
    let Some(skill) = list.get_mut(index as usize) else {
        return Ok(false);
    };
    let Some(skill) = skill.as_object_mut() else {
        return Ok(false);
    };
    match training_seconds {
        Some(seconds) => {
            skill.insert("state".to_string(), Value::from(1));
            skill.insert(
                "completeUpgradeTime".to_string(),
                Value::from(now.saturating_add(seconds)),
            );
        }
        None => {
            skill.insert("state".to_string(), Value::from(0));
            skill.insert("completeUpgradeTime".to_string(), Value::from(-1));
        }
    }
    crate::character::set_profile_value(state, inst, &char, template.as_deref(), "skills", skills)
}

fn settle_skill(
    state: &mut PlayerState,
    inst: i64,
    index: i64,
    target_level: i64,
) -> Result<bool, RuleError> {
    let Some(char) = crate::character::char_object(state, inst) else {
        return Ok(false);
    };
    let Some((_, template, profile)) = crate::character::active_profile(&char) else {
        return Ok(false);
    };
    let Some(mut skills) = profile.get("skills").cloned() else {
        return Ok(false);
    };
    let Some(list) = skills.as_array_mut() else {
        return Ok(false);
    };
    let Some(skill) = list.get_mut(index as usize) else {
        return Ok(false);
    };
    let Some(skill) = skill.as_object_mut() else {
        return Ok(false);
    };
    skill.insert("specializeLevel".to_string(), Value::from(target_level));
    skill.insert("state".to_string(), Value::from(0));
    skill.insert("completeUpgradeTime".to_string(), Value::from(-1));
    crate::character::set_profile_value(state, inst, &char, template.as_deref(), "skills", skills)
}

/// 仅真实升级推进任务。清理已满专精的旧训练记录仍只复位技能状态。
fn finish_training(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    index: i64,
    target_level: i64,
) -> Result<(), RuleError> {
    if settle_skill(state, inst, index, target_level)? {
        crate::mission::on_upgrade_specialization(state, package, target_level)?;
    }
    Ok(())
}

fn choose_room<'a>(
    rooms: &'a Map<String, Value>,
    char_inst_id: i64,
    found: Option<&'a String>,
) -> Option<(&'a String, &'a Value)> {
    if let Some(slot) = found {
        if let Some(room) = rooms.get(slot) {
            return Some((slot, room));
        }
    }
    let mut keys: Vec<&String> = rooms.keys().collect();
    keys.sort();
    for key in &keys {
        let Some(room) = rooms.get(*key) else {
            continue;
        };
        if trainee_inst(room) == char_inst_id {
            return Some((key, room));
        }
    }
    for key in &keys {
        let Some(room) = rooms.get(*key) else {
            continue;
        };
        let inst = trainee_inst(room);
        if inst <= 0 || trainee_state(room) == 0 {
            return Some((key, room));
        }
    }
    keys.first()
        .and_then(|key| rooms.get(*key).map(|room| (*key, room)))
}

/// 房间 speed 已包含在岗训练技能与中枢加成。
fn effective_training_speed(state: &mut PlayerState, slot_id: &str) -> f64 {
    1.0 + state
        .get_f64(&[
            "building",
            "rooms",
            TRAINING_ROOMS_FIELD,
            slot_id,
            "buff",
            "speed",
        ])
        .unwrap_or(0.0)
}

pub(crate) fn refresh_training_speeds(
    state: &mut PlayerState,
    now: i64,
) -> Result<usize, RuleError> {
    let Some(rooms) = training_rooms(state) else {
        return Ok(0);
    };
    let mut changed = 0;
    for (slot_id, room) in rooms {
        if trainee_state(&room) != 1 {
            continue;
        }
        let speed = effective_training_speed(state, &slot_id).max(0.01);
        let trainee = room.get("trainee").and_then(Value::as_object);
        let current = trainee
            .and_then(|trainee| trainee.get("speed"))
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN);
        if (current - speed).abs() > 1e-9 {
            let path = vec![
                "building".to_string(),
                "rooms".to_string(),
                TRAINING_ROOMS_FIELD.to_string(),
                slot_id.clone(),
                "trainee".to_string(),
                "speed".to_string(),
            ];
            set_scalar(state, &path, Value::from(speed))?;
            changed += 1;
        }
        if now > 0 {
            let inst = trainee
                .and_then(|trainee| trainee.get("charInstId"))
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            let skill = trainee
                .and_then(|trainee| trainee.get("targetSkill"))
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            let process = trainee
                .and_then(|trainee| trainee.get("processPoint"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let max_point =
                crate::ext::ext_get(state, &["building", "trainingMaxPoint", slot_id.as_str()])
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
            if inst > 0 && skill >= 0 && max_point > 0.0 {
                let remaining = (max_point - process).max(0.0);
                let eta = now.saturating_add((remaining / speed).ceil() as i64);
                let Some(char) = crate::character::char_object(state, inst) else {
                    continue;
                };
                let Some((_, template, profile)) = crate::character::active_profile(&char) else {
                    continue;
                };
                let Some(mut skills) = profile.get("skills").cloned() else {
                    continue;
                };
                let current_eta = skills
                    .as_array()
                    .and_then(|skills| skills.get(skill as usize))
                    .and_then(|entry| entry.get("completeUpgradeTime"))
                    .and_then(Value::as_i64);
                if current_eta != Some(eta) {
                    if let Some(entry) = skills
                        .as_array_mut()
                        .and_then(|skills| skills.get_mut(skill as usize))
                    {
                        entry["completeUpgradeTime"] = Value::from(eta);
                        crate::character::set_profile_value(
                            state,
                            inst,
                            &char,
                            template.as_deref(),
                            "skills",
                            skills,
                        )?;
                        changed += 1;
                    }
                }
            }
        }
    }
    Ok(changed)
}

pub(crate) fn reconcile_training_staffing(
    state: &mut PlayerState,
    package: &Package,
) -> Result<(), RuleError> {
    if training_assist_enabled(state) {
        let track_wisdom = training_wisdom_enabled(state);
        for (slot, room) in training_rooms(state).into_iter().flatten() {
            assistance::invalidate_changed_pair(state, &slot, &room)?;
            if track_wisdom {
                wisdom::validate_plan(state, package, &slot, &room)?;
            }
            reconcile_room_seats(state, &slot, &room)?;
            if track_wisdom {
                let current = state
                    .get(&["building", "rooms", TRAINING_ROOMS_FIELD, &slot])
                    .unwrap_or(Value::Null);
                wisdom::project(state, package, &slot, &current)?;
            }
        }
    }
    Ok(())
}

/// 房间工位是换班的共同事实来源；换教官时保留学员已经开始的训练。
fn reconcile_room_seats(state: &mut PlayerState, slot: &str, room: &Value) -> Result<(), RuleError> {
    if state
        .get_str(&["building", "roomSlots", slot, "roomId"])
        .as_deref()
        != Some(TRAINING_ROOM_TYPE)
    {
        return Ok(());
    }
    let ids = room_chars(state, slot);
    let trainer = ids.first().copied().filter(|id| *id > 0).unwrap_or(-1);
    let trainee = ids.get(1).copied().filter(|id| *id > 0).unwrap_or(-1);
    let running = trainee_state(room);
    let path = |actor, field| ["building", "rooms", TRAINING_ROOMS_FIELD, slot, actor, field];
    state.set_i64(&path("trainer", "charInstId"), trainer)?;
    state.set_i64(
        &path("trainer", "state"),
        if trainer <= 0 {
            0
        } else if matches!(running, 1 | 2) {
            running
        } else {
            3
        },
    )?;
    if !matches!(running, 1 | 2) && trainee != trainee_inst(room) {
        state.set_i64(&path("trainee", "charInstId"), trainee)?;
        state.set_i64(&path("trainee", "state"), if trainee > 0 { 3 } else { 0 })?;
        state.set_i64(&path("trainee", "targetSkill"), -1)?;
        state.set_f64(&path("trainee", "processPoint"), 0.0)?;
        state.set_f64(&path("trainee", "speed"), 1.0)?;
    }
    Ok(())
}

fn write_training_start(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: i64,
    target_skill: i64,
    now: i64,
    training_seconds: i64,
) -> Result<(), RuleError> {
    let base = vec![
        "building".to_string(),
        "rooms".to_string(),
        TRAINING_ROOMS_FIELD.to_string(),
        slot_id.to_string(),
    ];
    let mut trainee = base.clone();
    trainee.push("trainee".to_string());
    let fields: [(&str, Value); 5] = [
        ("charInstId", Value::from(char_inst_id)),
        ("state", Value::from(1)),
        ("targetSkill", Value::from(target_skill)),
        ("processPoint", Value::from(0.0)),
        (
            "speed",
            Value::from(effective_training_speed(state, slot_id)),
        ),
    ];
    for (field, value) in fields {
        let mut path = trainee.clone();
        path.push(field.to_string());
        set_scalar(state, &path, value)?;
    }
    crate::ext::ext_set_i64(
        state,
        &["building", "trainingMaxPoint", slot_id],
        training_seconds,
    )?;
    let has_trainer = state
        .get(&[
            "building",
            "rooms",
            TRAINING_ROOMS_FIELD,
            slot_id,
            "trainer",
        ])
        .is_some();
    if !has_trainer {
        let mut trainer_inst = base.clone();
        trainer_inst.extend(["trainer".to_string(), "charInstId".to_string()]);
        set_scalar(state, &trainer_inst, Value::from(-1))?;
    }
    let mut trainer_state = base.clone();
    trainer_state.extend(["trainer".to_string(), "state".to_string()]);
    set_scalar(state, &trainer_state, Value::from(1))?;
    let mut last_update = base;
    last_update.push("lastUpdateTime".to_string());
    set_scalar(state, &last_update, Value::from(now))?;
    Ok(())
}

pub fn upgrade_specialization(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: &UpgradeRequest,
    instant: bool,
) -> Result<SpecUpgradeOutcome, RuleError> {
    let event_time = now;
    let mut out = SpecUpgradeOutcome::default();
    let mut target_skill = request.skill_index.filter(|value| *value >= 0);
    // 自动推导只匹配 WAITING 工位；时间推进不会改变这类工位的学员。
    let trainee = request.char_inst_id.or_else(|| {
        let rooms = training_rooms(state)?;
        find_room(&rooms, None, target_skill, true).map(|(_, room)| trainee_inst(room))
    });
    if let Some(inst) = trainee.filter(|&inst| is_special_trainee(state, package, inst)) {
        out.char_inst_id = inst;
        out.reject = Some(SpecReject::SpecialOperator);
        return Ok(out);
    }
    let now = if training_assist_enabled(state) {
        now.max(crate::accrue::building_clock(state).unwrap_or(now))
    } else {
        now
    };
    // 先结算在训计划和本次协助时间，再读取下一次训练的减免。
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(rooms) = training_rooms(state) else {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    };
    if rooms.is_empty() {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    }
    let derived = find_room(&rooms, request.char_inst_id, target_skill, true);
    let char_inst_id = request
        .char_inst_id
        .or_else(|| derived.map(|(_, room)| trainee_inst(room)))
        .unwrap_or(-1);
    if char_inst_id <= 0 {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    }
    if target_skill.is_none() {
        target_skill = derived
            .and_then(|(_, room)| room_trainee(room))
            .and_then(|trainee| trainee.get("targetSkill"))
            .and_then(Value::as_i64)
            .filter(|value| *value >= 0);
    }
    let Some(target_skill) = target_skill else {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    };
    out.char_inst_id = char_inst_id;
    out.target_skill = target_skill;

    let key = char_key(char_inst_id);
    let Some(troop_char) = state.get(&["troop", "chars", key.as_str()]) else {
        out.reject = Some(SpecReject::NoChar);
        return Ok(out);
    };
    let Some(troop_char) = troop_char.as_object() else {
        out.reject = Some(SpecReject::NoChar);
        return Ok(out);
    };
    let Some((char_id, _, _)) = crate::character::active_profile(troop_char) else {
        out.reject = Some(SpecReject::NoChar);
        return Ok(out);
    };
    let evolve_phase = troop_char
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let Some(skill) = read_skill(state, char_inst_id, target_skill) else {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    };
    let Some(skill) = skill.as_object() else {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    };
    if skill.get("unlock").and_then(Value::as_i64).unwrap_or(0) != 1 {
        out.reject = Some(SpecReject::SkillLocked);
        return Ok(out);
    }
    let specialize_level = skill
        .get("specializeLevel")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    if specialize_level >= 3 {
        out.reject = Some(SpecReject::MaxLevel);
        return Ok(out);
    }
    let target_level = specialize_level + 1;
    if request.target_level.is_some_and(|quoted| quoted != target_level) {
        out.reject = Some(SpecReject::TargetLevelMismatch);
        return Ok(out);
    }
    out.target_level = target_level;
    if evolve_phase < 2 {
        out.reject = Some(SpecReject::NeedElite);
        return Ok(out);
    }
    if !has_max_main_skill(package, troop_char) {
        out.reject = Some(SpecReject::NeedSkillLevel);
        return Ok(out);
    }
    // 配置切换（等待 → 即时）遗留：材料在发起时已扣，直接结算，不重复扣费。
    let skill_state = skill.get("state").and_then(Value::as_i64).unwrap_or(0);
    let complete_at = skill
        .get("completeUpgradeTime")
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    let Some((slot_id, room)) = choose_room(&rooms, char_inst_id, derived.map(|(slot, _)| slot))
    else {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    };
    let slot_id = slot_id.clone();
    let room_state = trainee_state(room);
    let stored_skill = room_trainee(room)
        .and_then(|trainee| trainee.get("targetSkill"))
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    let matching_plan = trainee_inst(room) == char_inst_id
        && stored_skill == target_skill
        && matches!(room_state, 1 | 2);
    if instant && matching_plan && skill_state == 1 && complete_at > 0 {
        finish_training(state, package, char_inst_id, target_skill, target_level)?;
        if training_assist_enabled(state) && room_state == 1 {
            assistance::clear(state, &slot_id)?;
            if training_wisdom_enabled(state) {
                wisdom::cancel_plan(state, &slot_id)?;
            }
        }
        reset_trainee_waiting(state, &slot_id, char_inst_id, now)?;
        out.applied = true;
        out.instant = true;
        out.complete_time = now;
        return Ok(out);
    }
    // 包括重复发起自己的训练和覆盖待领取结果：都不能再次扣费或重置进度。
    // 孤立的 skill.state=1 也不能被当成新的免费／付费训练计划。
    if matches!(room_state, 1 | 2) || skill_state != 0 || complete_at > 0 {
        out.reject = Some(SpecReject::TrainerBusy);
        return Ok(out);
    }
    let Some(cond) = spec_cond(package, &char_id, target_skill, target_level) else {
        out.reject = Some(SpecReject::NoCondition);
        return Ok(out);
    };
    if evolve_phase < cond.phase_need {
        out.reject = Some(SpecReject::NeedPhase);
        return Ok(out);
    }
    if target_level > room_level(state, &slot_id) {
        out.reject = Some(SpecReject::RoomLevelTooLow);
        return Ok(out);
    }
    if !crate::character::costs_affordable(state, &cond.costs) {
        out.reject = Some(SpecReject::CannotAfford);
        return Ok(out);
    }
    crate::character::pay_costs(state, package, event_time, &cond.costs)?;

    let slot_chars = room_chars(state, &slot_id);
    let trainer = trainer_inst(room, &slot_chars);
    let wisdom = if trainer > 0 && !is_dispersed(state, trainer) {
        wisdom_profession(state, package, trainer)
    } else {
        None
    };
    let track_wisdom = training_wisdom_enabled(state);
    if target_level == 1 {
        if let Some(profession) = wisdom {
            let matches = match profession {
                Some(wanted) => char_profession(
                    package, &char_id, crate::building_skills::skill_data_fixes_enabled(state),
                ).is_some_and(|own| own == wanted),
                None => true,
            };
            let full = if track_wisdom {
                assistance::pair(state, &slot_id, room) == Some((trainer, char_inst_id))
                    && wisdom::points(state, trainer) >= wisdom::cap(package)
            } else {
                wisdom_points(room) >= WISDOM_CAP
            };
            if matches && full {
                finish_training(state, package, char_inst_id, target_skill, target_level)?;
                if track_wisdom {
                    wisdom::consume(state, package, &slot_id, room, trainer)?;
                } else {
                    set_wisdom(state, &slot_id, 0, false, true, None)?;
                }
                reset_trainee_waiting(state, &slot_id, char_inst_id, now)?;
                out.applied = true;
                out.instant = true;
                out.complete_time = now;
                return Ok(out);
            }
        }
    }

    if instant {
        finish_training(state, package, char_inst_id, target_skill, target_level)?;
        reset_trainee_waiting(state, &slot_id, char_inst_id, now)?;
        out.applied = true;
        out.instant = true;
        out.complete_time = now;
        return Ok(out);
    }

    let reduction = training_time_reduction(state, package, room, &slot_id, char_inst_id)?;
    let max_point = ((cond.lvl_up_time as f64 * (1.0 - reduction)).round() as i64).max(1);
    let effective_speed = effective_training_speed(state, &slot_id).max(0.01);
    let completion_seconds = (max_point as f64 / effective_speed).ceil() as i64;
    write_skill(
        state,
        char_inst_id,
        target_skill,
        now,
        Some(completion_seconds.max(1)),
    )?;
    write_training_start(state, &slot_id, char_inst_id, target_skill, now, max_point)?;
    if track_wisdom {
        wisdom::start_plan(state, package, &slot_id, room, char_inst_id, target_level)?;
    }
    // 速度技能依赖刚写入的训练目标，先刷新再返回完成时刻。
    if crate::accrue::building_clock(state).is_some() {
        crate::recompute_char_scales_at(state, Some(package), now)?;
    }
    out.applied = true;
    out.complete_time = read_skill(state, char_inst_id, target_skill)
        .and_then(|skill| skill.get("completeUpgradeTime")?.as_i64())
        .unwrap_or_else(|| now.saturating_add(completion_seconds.max(1)));
    Ok(out)
}

pub fn complete_upgrade_specialization(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
) -> Result<SpecCompleteOutcome, RuleError> {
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
) -> Result<SpecCompleteOutcome, RuleError> {
    let now = if training_assist_enabled(state) {
        now.max(crate::accrue::building_clock(state).unwrap_or(now))
    } else {
        now
    };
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
    let inst = char_inst_id
        .or_else(|| derived.map(|(_, room)| trainee_inst(room)))
        .unwrap_or(-1);
    if inst <= 0 {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    }
    let mut skill_index = target_skill.filter(|value| *value >= 0);
    if skill_index.is_none() {
        skill_index = derived
            .and_then(|(_, room)| room_trainee(room))
            .and_then(|trainee| trainee.get("targetSkill"))
            .and_then(Value::as_i64)
            .filter(|value| *value >= 0);
    }
    let Some(skill_index) = skill_index else {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    };
    out.char_inst_id = inst;
    out.target_skill = skill_index;
    let (slot_id, room) = match choose_room(&rooms, inst, derived.map(|(slot, _)| slot)) {
        Some(found) => (found.0.clone(), found.1.clone()),
        None => {
            out.reject = Some(SpecReject::NoTrainee);
            return Ok(out);
        }
    };
    // 官服导入档没有私有训练上限，须以本室待领计划和技能下标为准。
    let trained_inst = trainee_inst(&room);
    let trained_skill = room_trainee(&room)
        .and_then(|trainee| trainee.get("targetSkill"))
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    if trained_inst != inst || trainee_state(&room) != 2 {
        out.reject = Some(SpecReject::NoTrainee);
        return Ok(out);
    }
    if trained_skill < 0 || trained_skill != skill_index {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    }
    let key = char_key(inst);
    let Some(troop_char) = state.get(&["troop", "chars", key.as_str()]) else {
        out.reject = Some(SpecReject::NoChar);
        return Ok(out);
    };
    let Some(troop_char) = troop_char.as_object() else {
        out.reject = Some(SpecReject::NoChar);
        return Ok(out);
    };
    if crate::character::char_id_of(troop_char)
        .is_some_and(|char_id| crate::special_operator::is_special_operator(package, &char_id))
    {
        out.reject = Some(SpecReject::SpecialOperator);
        return Ok(out);
    }
    let Some(skill) = read_skill(state, inst, skill_index) else {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    };
    let Some(skill) = skill.as_object() else {
        out.reject = Some(SpecReject::NoSkill);
        return Ok(out);
    };
    let specialize_level = skill
        .get("specializeLevel")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    if specialize_level >= 3 {
        out.reject = Some(SpecReject::MaxLevel);
        return Ok(out);
    }
    let settled_level = specialize_level + 1;
    finish_training(state, package, inst, skill_index, settled_level)?;
    reset_trainee_waiting(state, &slot_id, inst, now)?;
    out.settled_level = settled_level;
    // 新记录在实际完训时已结算武道；旧记录仍按领取时的教官累计。
    let slot_chars = room_chars(state, &slot_id);
    let trainer = trainer_inst(&room, &slot_chars);
    if training_wisdom_enabled(state) {
        out.wisdom_points = wisdom::points(state, trainer);
    } else if trainer > 0 && !is_dispersed(state, trainer) {
        if let Some(_profession) = wisdom_profession(state, package, trainer) {
            let current = wisdom_points(&room);
            let next = (current + settled_level).min(WISDOM_CAP);
            set_wisdom(state, &slot_id, next, next >= WISDOM_CAP, false, Some(true))?;
            out.wisdom_points = next;
        }
    }
    out.applied = true;
    Ok(out)
}
