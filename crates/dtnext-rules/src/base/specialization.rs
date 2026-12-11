//! 训练室技能专精（M2 第四十一切片）：/building/upgradeSpecialization（开始训练）
//! 与 /building/completeUpgradeSpecialization（领取）。
//!
//! 语义来源（与 DoctorateTs 参考实现对齐）：
//! app/game/modules/building/logic/construction.ts 的 upgradeSpecialization /
//! completeUpgradeSpecialization / resetTraineeWaiting，以及 mastery.ts 的 getSpecCond。
//!
//! 官方机制（prts.wiki 训练室页）：
//! - 专精条件：精英 2 + 技能 7 级；单技能最高专三；专精等级上限 = 训练室等级；
//! - 专精配置来自 character_table.Characters[charId].Skills[i].SpecializeLevelUpData[targetLevel-1]
//!   （2.7.71 起由 levelUpCostCond 更名；字段 LvlUpTime / LevelUpCost / UnlockCond.Phase）；
//! - trainee 状态：EMPTY=0 / TRAINING=1 / OUTOFDATE=2 / WAITING=3；训练进度由
//!   crate::accrue::accrue_training 按 processPoint 推进，到 maxPoint 置 2（待领取）；
//! - trainee 恒为对象（置 null 会让客户端读 trainee.charInstId 崩溃 → 存档破坏），
//!   复位只改字段（state=3 WAITING、targetSkill=-1）。
//!
//! 状态写入约定（见 docs/design.md §5）：PlayerState 的 Raw 叶子不能再往下写子路径，
//! 因此这里对 training 房间只写标量叶子（trainee.xxx / trainer.xxx / lastUpdateTime），
//! 技能表则整体读改写当前职业的 skills（数组在该模型里本来就是 Raw 叶子）。
//!
//! 与参考实现的已知差异（README 记录）：
//! - 同一组干员单次实际协助满 5 小时，在下一次训练开始时将基础时长减半；
//!   旧 WAL 在启用实际协助计时前仍读取 `warmupSec`。
//! - 武道由全程协助的教官在训练完成时累计，按教官实例存点，满点可即时完成近卫专一；
//! - 训练推进挂在 /building/sync 的 tick 与领取请求前的按需结算上（两者等价）。
//! - `trainee.speed = 1 + room.buff.speed`，`maxPoint` 保留基础秒数；skill
//!   `completeUpgradeTime = now + ceil(maxPoint/speed)`，换班改变速度后按剩余点数重算 ETA。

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

/// character_table 的表名/容器（与 room_speed 等模块同口径）。
pub const CHARACTER_TABLE: &str = "character_table";
/// character_table 的主键容器。
pub const CHARS_CONTAINER: &str = "Characters";
/// 物品类型枚举名（LevelUpCost[].Type → MATERIAL / GOLD ...）。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 干员职业枚举名（CharacterData.Profession 用 ProfessionCategory 位值）。
pub const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";

/// 训练室容器字段（building.rooms.TRAINING）。
pub const TRAINING_ROOMS_FIELD: &str = "TRAINING";
/// 训练室房间类型名（buff RoomType 过滤用）。
pub const TRAINING_ROOM_TYPE: &str = "TRAINING";

/// 武道（train_spd_bd&reduceTime）累计上限（官方 gamedata_const：3 点）。
pub const WISDOM_CAP: i64 = 3;
/// 存档缺失训练室等级时的兜底（参考实现 ?? 3）。
const DEFAULT_ROOM_LEVEL: i64 = 3;
/// 专精基础训练时长兜底（官方专一 8 小时）。
const DEFAULT_LVL_UP_TIME: i64 = 28800;

/// 专精材料（character_table LevelUpCost 的一件，对齐 ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecCostItem {
    pub id: String,
    /// 物品类型名（MATERIAL / GOLD ...）。
    pub ty: String,
    pub count: i64,
}

/// 某个专精档位的配置（LvlUpTime / 材料 / 精英化前置）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecCond {
    /// 基础训练时长（秒）：专一 28800 / 专二 57600 / 专三 86400。
    pub lvl_up_time: i64,
    pub costs: Vec<SpecCostItem>,
    /// 该档位自带的精英化前置（官方数据恒为 2）。
    pub phase_need: i64,
}

/// 升级请求（客户端 CS UpgradeSpecializationRequest 的可选字段）。
#[derive(Debug, Clone, Default)]
pub struct UpgradeRequest {
    pub char_inst_id: Option<i64>,
    /// CS 唯一实际发送的字段：技能下标。
    pub skill_index: Option<i64>,
    /// 兼容字段（参考实现不消费）。
    pub target_level: Option<i64>,
}

/// 升级被拒绝的原因（不写状态、空增量）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecReject {
    /// 找不到训练室或待训练干员。
    NoTrainee,
    /// 干员不存在。
    NoChar,
    /// 特勤干员只通过特勤培训提升专精。
    SpecialOperator,
    /// 技能下标越界。
    NoSkill,
    /// 技能未解锁（skill.unlock != 1）。
    SkillLocked,
    /// 未精英 2。
    NeedElite,
    /// 技能等级 < 7。
    NeedSkillLevel,
    /// 已专三。
    MaxLevel,
    /// 客户端报价不是当前技能的下一档。
    TargetLevelMismatch,
    /// 训练室等级 < 目标专精等级。
    RoomLevelTooLow,
    /// 该档位没有专精配置。
    NoCondition,
    /// 档位自带的精英化前置未满足。
    NeedPhase,
    /// 已有训练或待领取计划（同一训练室只能一个训练计划）。
    TrainerBusy,
    /// 材料不足。
    CannotAfford,
}

impl SpecReject {
    /// 日志/诊断用的稳定短名。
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

/// 开始训练的结果。
#[derive(Debug, Clone, Default)]
pub struct SpecUpgradeOutcome {
    pub applied: bool,
    pub reject: Option<SpecReject>,
    pub char_inst_id: i64,
    pub target_skill: i64,
    pub target_level: i64,
    /// 即时完成（配置 specialization_time_zero 或武道触发）。
    pub instant: bool,
    /// 训练完成时刻（即时完成 = now）。
    pub complete_time: i64,
}

/// 领取专精的结果。
#[derive(Debug, Clone, Default)]
pub struct SpecCompleteOutcome {
    pub applied: bool,
    pub reject: Option<SpecReject>,
    pub char_inst_id: i64,
    pub target_skill: i64,
    /// 结算后的专精等级。
    pub settled_level: i64,
    /// 结算后的武道点数（无教官技能 = 0）。
    pub wisdom_points: i64,
}

/// 读取专精档位配置（character_table 的 SpecializeLevelUpData）。
///
/// 干员/技能/档位缺失返回 None；LvlUpTime 缺失按专一 8 小时兜底。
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
        .record("char_patch_table", "PatchChars", char_id)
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
    let mut costs = Vec::new();
    if let Some(list) = entry.list("LevelUpCost") {
        for index in 0..list.len() {
            let Some(item) = list.table(index) else {
                continue;
            };
            let ty = item.i64("Type").unwrap_or(0);
            costs.push(SpecCostItem {
                id: item.str("Id").unwrap_or_default().to_string(),
                ty: package
                    .enum_name(ITEM_TYPE_ENUM, ty)
                    .unwrap_or("MATERIAL")
                    .to_string(),
                count: item.i64("Count").unwrap_or(0),
            });
        }
    }
    Some(SpecCond {
        lvl_up_time,
        costs,
        phase_need,
    })
}

/// 干员职业名（CharacterData.Profession → WARRIOR / PIONEER ...）。
pub(crate) fn char_profession(package: &Package, char_id: &str, bit_mask: bool) -> Option<String> {
    let record = package
        .record("char_patch_table", "PatchChars", char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))?;
    let value = record.i64("Profession").unwrap_or(0);
    let name = if bit_mask {
        if value <= 0 || value.count_ones() != 1 {
            return None;
        }
        package.enum_name("enum__Torappu_ProfessionID", i64::from(value.trailing_zeros()))
    } else {
        package.enum_name(PROFESSION_ENUM, value)
    };
    name.map(str::to_string)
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
    usize::try_from(crate::char_ops::char_i64(operator, "mainSkillLvl").unwrap_or(0))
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
    let Some(operator) = crate::char_ops::char_object(state, inst) else {
        return false;
    };
    if !has_max_main_skill(package, &operator) {
        return false;
    }
    let Some((char_id, _, profile)) = crate::char_ops::active_profile(&operator) else {
        return false;
    };
    if crate::special_operator::is_special_operator(package, &char_id) {
        return false;
    }
    let Some(definitions) = package
        .record("char_patch_table", "PatchChars", &char_id)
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

/// 训练室容器（building.rooms.TRAINING）的只读克隆。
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

/// 按 charInstId / targetSkill 的匹配条件找训练室（参考实现的推导顺序）。
fn find_room<'a>(
    rooms: &'a Map<String, Value>,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
    waiting_only: bool,
) -> Option<(&'a String, &'a Value)> {
    // Map 的键序在 serde_json 下是 BTreeMap（稳定）；显式排序保证回放确定性。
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

/// 训练室等级（building.roomSlots[slot].level；缺失按 3 兜底）。
fn room_level(state: &mut PlayerState, slot_id: &str) -> i64 {
    state
        .get_i64(&["building", "roomSlots", slot_id, "level"])
        .unwrap_or(DEFAULT_ROOM_LEVEL)
}

/// 训练室当前进驻干员（roomSlots[slot].charInstIds）。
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

/// 教官 charInstId：room.trainer.charInstId > 0 时优先，否则训练位第 1 位。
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

/// 干员是否涣散（心情 AP <= 0；缺失按不涣散处理）。
fn is_dispersed(state: &mut PlayerState, inst: i64) -> bool {
    let key = char_key(inst);
    state
        .get(&["building", "chars", key.as_str(), "ap"])
        .and_then(|value| number(&value))
        .is_some_and(|ap| ap <= 0.0)
}

/// 教官是否有武道技能（train_spd_bd&reduceTime），返回目标职业过滤。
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

/// 武道累计点数（room.buff.reduceTimeBd.cnt；缺失按 0）。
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

/// 复位训练室为 WAITING（只改字段，trainee 保留对象）。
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

/// 读当前职业的技能条目（含原生 PlayerCharPatch）。
pub(crate) fn read_skill(state: &mut PlayerState, inst: i64, index: i64) -> Option<Value> {
    let char = crate::char_ops::char_object(state, inst)?;
    let (_, _, profile) = crate::char_ops::active_profile(&char)?;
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
    let Some(char) = crate::char_ops::char_object(state, inst) else { return Ok(()) };
    let Some((_, template, profile)) = crate::char_ops::active_profile(&char) else {
        return Ok(());
    };
    let Some(mut skills) = profile.get("skills").cloned() else { return Ok(()) };
    if let Some(skill) = skills.as_array_mut().and_then(|skills| skills.get_mut(index)) {
        if let Some(ts) = skill["completeUpgradeTime"].as_i64().filter(|&ts| ts > 0) {
            skill["completeUpgradeTime"] = Value::from(ts.saturating_sub(seconds).max(1));
            crate::char_ops::set_profile_value(state, inst, &char, template.as_deref(), "skills", skills)?;
        }
    }
    Ok(())
}

/// 整体读改写技能数组：settle=true 结算专精，否则标记训练中。
fn write_skill(
    state: &mut PlayerState,
    inst: i64,
    index: i64,
    now: i64,
    training_seconds: Option<i64>,
) -> Result<bool, RuleError> {
    let Some(char) = crate::char_ops::char_object(state, inst) else {
        return Ok(false);
    };
    let Some((_, template, profile)) = crate::char_ops::active_profile(&char) else {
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
    crate::char_ops::set_profile_value(state, inst, &char, template.as_deref(), "skills", skills)
}

/// 结算专精：specializeLevel = target_level，state=0，completeUpgradeTime=-1。
fn settle_skill(
    state: &mut PlayerState,
    inst: i64,
    index: i64,
    target_level: i64,
) -> Result<bool, RuleError> {
    let Some(char) = crate::char_ops::char_object(state, inst) else {
        return Ok(false);
    };
    let Some((_, template, profile)) = crate::char_ops::active_profile(&char) else {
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
    crate::char_ops::set_profile_value(state, inst, &char, template.as_deref(), "skills", skills)
}

/// 材料足额校验：返回第一件不足的材料。
fn short_cost(state: &mut PlayerState, costs: &[SpecCostItem]) -> Option<SpecCostItem> {
    for item in costs {
        if item.count <= 0 {
            continue;
        }
        let have = if item.ty == "GOLD" {
            state.get_i64(&["status", "gold"]).unwrap_or(0)
        } else {
            state.inventory_count(&item.id)
        };
        if have < item.count {
            return Some(item.clone());
        }
    }
    None
}

/// 扣减材料（GOLD 走 status.gold，其余走 inventory）。
fn pay_costs(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    costs: &[SpecCostItem],
) -> Result<(), RuleError> {
    for item in costs {
        if item.count <= 0 {
            continue;
        }
        if item.ty == "GOLD" {
            crate::item::debit_gold(state, Some(package), now, item.count)?;
        } else {
            state.inventory_add(&item.id, -item.count)?;
        }
    }
    Ok(())
}

/// 选训练室：优先该干员已在的房，其次空训练位，最后第一个房间（参考实现口径）。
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

/// 训练室当前有效速度（1 + 房间 `buff.speed`）。房间 speed 已包含在岗训练技能与中枢全局训练加成。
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

/// 换班/中枢变更后刷新进行中训练的计划速度与剩余 ETA。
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
                let Some(char) = crate::char_ops::char_object(state, inst) else {
                    continue;
                };
                let Some((_, template, profile)) = crate::char_ops::active_profile(&char) else {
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
                        crate::char_ops::set_profile_value(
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

/// 写训练开始后的 trainee/trainer/lastUpdateTime（逐标量叶子）。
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
    // 训练时长上限属于服务端扩展（旧版写 trainee.maxPoint，客户端契约里没有）。
    crate::ext::ext_set_i64(
        state,
        &["building", "trainingMaxPoint", slot_id],
        training_seconds,
    )?;
    // trainer：缺失时按参考实现建 {charInstId:-1,state:1}（只写标量，保持对象可继续写）。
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

/// /building/upgradeSpecialization：开始（或在即时模式下直接完成）专精训练。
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
    // 训练室推导：显式 charInstId 优先；否则找 WAITING 且 targetSkill 匹配的 trainee。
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
    let Some((char_id, _, _)) = crate::char_ops::active_profile(troop_char) else {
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
        settle_skill(state, char_inst_id, target_skill, target_level)?;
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
    if short_cost(state, &cond.costs).is_some() {
        out.reject = Some(SpecReject::CannotAfford);
        return Ok(out);
    }
    pay_costs(state, package, event_time, &cond.costs)?;

    // 武道：累计满上限 + 教官持有技能 + 职业匹配 + 目标专一 → 立即完成并消耗。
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
                settle_skill(state, char_inst_id, target_skill, target_level)?;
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
        settle_skill(state, char_inst_id, target_skill, target_level)?;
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

/// /building/completeUpgradeSpecialization：领取训练完成的专精。
///
/// 先按 now 结算训练进度（等价于客户端先做一次 /building/sync），再做时长门控。
pub fn complete_upgrade_specialization(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
) -> Result<SpecCompleteOutcome, RuleError> {
    // 只有成功领取才提交按需时间推进；非法或未完成请求不留下缺少 WAL 的部分变化。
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
    // 按需结算训练进度（与 /building/sync 的 accrue_training 同语义）。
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
    // 完成的必须是本室在训、且已到达「待领取」（state=2）的训练计划：此前只按请求 targetSkill
    // 结算，空训练位也能把任意已解锁技能直接结算（零材料专精），请求技能与在训技能不一致时
    // 同样会白送另一技能的专精等级；state 由训练开始/结算维护，官方导入档同样带 state=2，
    // 因此不再依赖 dnExt 的 trainingMaxPoint（种子档没有该键，旧判定会拒绝合法领取）。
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
    if crate::char_ops::char_id_of(troop_char)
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
    settle_skill(state, inst, skill_index, settled_level)?;
    // 仅结算成功才复位 trainee（保留对象）。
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
    // 任务事件：专精等级结算（参考实现 char.ts / construction.ts 在结算后 emit UpgradeSpecialization）。
    crate::mission::on_upgrade_specialization(state, package, settled_level)?;
    Ok(out)
}
