//! charBuild 基础养成端点（切片 50）：默认技能 / 技能等级 / 皮肤 / 模组模板 / 皮肤特殊态 /
//! 潜能 / 语音 / 星级标记 / 锁定与出售（空操作）。
//!
//! 语义对照参考实现 D:/develop/DoctorateTs/app/game/modules/character/char.ts：
//! - setDefaultSkill：索引 -1 或指向已解锁技能；越界/未解锁/实例不存在一律空增量；
//! - upgradeSkill：AllSkillLvlup 逐档累计 LvlUpCost 扣费，target 必须 > 当前等级，且每档须满足
//!   该档 UnlockCond.Phase 的精英化前置（2/3/4 级需 PHASE_0，5/6/7 级需 PHASE_1，即 E0 最高 4 级）；
//! - changeCharSkin：皮肤必须在 skin_table.CharSkins 且属于该干员；默认皮 #1 与精英化皮 #2
//!   （evolvePhase >= 2）免持有校验，其余必须在 skin.characterSkins 里；
//! - changeCharTemplate：模板必须登记在 char_patch_table.Infos[charId].TmplIds；首次切到某模板
//!   时按基础形态复制一份 tmpl 条目；传空串或自身 charId 表示切回基础形态（把 currentTmpl 置 null）；
//! - changeSkinSpState：皮肤必须存在，写 skin.skinSp[skinId] = bool；
//! - boostPotential：只接受该干员的潜能道具（PotentialItemId/Classic/Activity）或通用满潜凭证，
//!   targetRank 钳制到 [当前+1, MaxPotentialLevel]，扣 1 件后写 potentialRank；
//! - setCharVoiceLan / batchSetCharVoiceLan：写 troop.chars[].voiceLan，批量版同时写
//!   status.globalVoiceLan 与 npcAudio.*.npcShowAudioInfoFlag；
//! - changeMarkStar：按 charId 找实例写 starMark（请求键 set，兼容 chrIdDict）；
//! - lockChar / sellChar：2.7 客户端数据模型无 locked 字段、官方已下架出售，均为校验空操作。
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::RuleError;

/// character_table 的表名/容器（与 specialization 等模块同口径）。
pub const CHARACTER_TABLE: &str = "character_table";
pub const CHARS_CONTAINER: &str = "Characters";
/// 物品类型枚举名（LvlUpCost[].Type → MATERIAL / GOLD ...）。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 皮肤表与皮肤容器。
pub const SKIN_TABLE: &str = "skin_table";
pub const SKINS_CONTAINER: &str = "CharSkins";
/// 干员模板（异格）表与容器。
pub const CHAR_PATCH_TABLE: &str = "char_patch_table";
pub const PATCH_INFOS_CONTAINER: &str = "Infos";
/// 通用满潜凭证（任意干员可用）。
pub const FULL_POTENTIAL_VOUCHER: &str = "VOUCHER_FULL_POTENTIAL";
/// 潜能上限兜底（官方 MaxPotentialLevel 恒为 5）。
const DEFAULT_MAX_POTENTIAL: i64 = 5;

/// 养成操作的统一结果（写端点都回 delta，只有 boostPotential 额外回 result）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CharOutcome {
    /// 是否真的写了状态（false = 空增量）。
    pub changed: bool,
    /// boostPotential 的业务结果字段（参考实现恒回 1）。
    pub result: i64,
    /// 参与操作的干员实例（日志用，-1 = 列表型端点）。
    pub char_inst_id: i64,
}

impl CharOutcome {
    fn empty(char_inst_id: i64) -> Self {
        Self {
            changed: false,
            result: 0,
            char_inst_id,
        }
    }

    fn done(char_inst_id: i64) -> Self {
        Self {
            changed: true,
            result: 1,
            char_inst_id,
        }
    }
}

/// 养成材料（character_table LvlUpCost 的一件，对齐 ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharCostItem {
    pub id: String,
    /// 物品类型名（MATERIAL / GOLD ...）。
    pub ty: String,
    pub count: i64,
}

pub(crate) fn char_key(inst: i64) -> String {
    inst.to_string()
}

pub(crate) fn char_object(state: &mut PlayerState, char_inst_id: i64) -> Option<Map<String, Value>> {
    let key = char_key(char_inst_id);
    state
        .get(&["troop", "chars", key.as_str()])?
        .as_object()
        .cloned()
}

pub(crate) fn char_id_of(char: &Map<String, Value>) -> Option<String> {
    char.get("charId")
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub(crate) fn char_i64(char: &Map<String, Value>, name: &str) -> Option<i64> {
    char.get(name).and_then(Value::as_i64)
}

fn string_value(text: &str) -> Value {
    Value::String(text.to_string())
}

pub(crate) fn set_char_value(
    state: &mut PlayerState,
    char_inst_id: i64,
    name: &str,
    value: Value,
) -> Result<bool, RuleError> {
    let key = char_key(char_inst_id);
    Ok(state.set_value(
        &["troop", "chars", key.as_str(), name],
        value,
    )?)
}

pub(crate) fn active_profile(char: &Map<String, Value>) -> Option<(String, Option<String>, Map<String, Value>)> {
    let base = char_id_of(char)?;
    let target = char
        .get("currentTmpl")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(&base);
    let templates = char.get("tmpl").and_then(Value::as_object);
    if let Some(profile) = templates.and_then(|map| map.get(target)) {
        return Some((target.to_string(), Some(target.to_string()), profile.as_object()?.clone()));
    }
    if target != base {
        return None;
    }
    Some((base, None, char.clone()))
}

pub(crate) fn set_profile_value(
    state: &mut PlayerState,
    char_inst_id: i64,
    char: &Map<String, Value>,
    template: Option<&str>,
    name: &str,
    value: Value,
) -> Result<bool, RuleError> {
    let Some(template) = template else {
        return set_char_value(state, char_inst_id, name, value);
    };
    let Some(mut templates) = char.get("tmpl").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(profile) = templates.get_mut(template).and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    profile.insert(name.to_string(), value);
    set_char_value(state, char_inst_id, "tmpl", Value::Object(templates))
}

/// 技能升级计划：逐档材料 + 每档目的等级的精英化前置。
struct SkillUpgradePlan {
    costs: Vec<CharCostItem>,
    /// (目的等级, 需要的精英化档位)；取自 AllSkillLvlup[level-2].UnlockCond.Phase。
    phase_needs: Vec<(i64, i64)>,
}

/// 读 AllSkillLvlup[from_level-1..target_level-1]：累加各档 LvlUpCost，并收集每档
/// 目的等级的精英化前置（数据实测：升到 2/3/4 级需 PHASE_0，升到 5/6/7 级需 PHASE_1）。
fn skill_upgrade_plan(
    package: &Package,
    char_id: &str,
    from_level: i64,
    target_level: i64,
) -> Option<SkillUpgradePlan> {
    let record = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let levels = record.list("AllSkillLvlup")?;
    if target_level < 2 || (target_level - 2) as usize >= levels.len() {
        return None;
    }
    let mut merged: Vec<CharCostItem> = Vec::new();
    let mut phase_needs: Vec<(i64, i64)> = Vec::new();
    for level in from_level..target_level {
        if level < 1 {
            continue;
        }
        let Some(entry) = levels.table((level - 1) as usize) else {
            continue;
        };
        // 该档的 UnlockCond.Phase 是「升到目的等级 level+1」所需的精英化档位。
        let phase_need = entry
            .table("UnlockCond")
            .and_then(|cond| cond.i64("Phase"))
            .unwrap_or(0)
            .max(0);
        phase_needs.push((level + 1, phase_need));
        let Some(costs) = entry.list("LvlUpCost") else {
            continue;
        };
        for index in 0..costs.len() {
            let Some(item) = costs.table(index) else {
                continue;
            };
            let id = item.str("Id").unwrap_or_default().to_string();
            let ty = package
                .enum_name(ITEM_TYPE_ENUM, item.i64("Type").unwrap_or(0))
                .unwrap_or("MATERIAL")
                .to_string();
            let count = item.i64("Count").unwrap_or(0);
            if count <= 0 {
                continue;
            }
            match merged.iter_mut().find(|cost| cost.id == id && cost.ty == ty) {
                Some(cost) => cost.count += count,
                None => merged.push(CharCostItem { id, ty, count }),
            }
        }
    }
    Some(SkillUpgradePlan {
        costs: merged,
        phase_needs,
    })
}

/// 材料是否足额（GOLD 走 status.gold，其余走 inventory）。
pub(crate) fn costs_affordable(state: &mut PlayerState, costs: &[CharCostItem]) -> bool {
    for cost in costs {
        let have = if cost.ty == "GOLD" {
            state.get_i64(&["status", "gold"]).unwrap_or(0)
        } else {
            state.inventory_count(&cost.id)
        };
        if have < cost.count {
            return false;
        }
    }
    true
}

/// 扣减材料（先校验后扣，避免半途失败）。
pub(crate) fn pay_costs(state: &mut PlayerState, costs: &[CharCostItem]) -> Result<(), RuleError> {
    for cost in costs {
        if cost.ty == "GOLD" {
            let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
            state.set_i64(&["status", "gold"], gold - cost.count)?;
        } else {
            state.inventory_add(&cost.id, -cost.count)?;
        }
    }
    Ok(())
}

/// /charBuild/setDefaultSkill：设置默认技能（-1 = 无默认技能）。
pub fn set_default_skill(
    state: &mut PlayerState,
    char_inst_id: i64,
    default_skill_index: i64,
) -> Result<CharOutcome, RuleError> {
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let skills = char.get("skills").and_then(Value::as_array);
    let unlocked = |index: i64| -> bool {
        let Some(skills) = skills else {
            return false;
        };
        let Some(skill) = skills.get(index as usize).and_then(Value::as_object) else {
            return false;
        };
        skill.get("unlock").and_then(Value::as_i64) == Some(1)
    };
    let valid = default_skill_index == -1
        || (default_skill_index >= 0
            && (default_skill_index as usize) < skills.map(Vec::len).unwrap_or(0)
            && unlocked(default_skill_index));
    if !valid {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let changed = set_char_value(
        state,
        char_inst_id,
        "defaultSkillIndex",
        Value::from(default_skill_index),
    )?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id,
    })
}

/// /charBuild/upgradeSkill：主技能等级 1→7（逐档累计材料）。
pub fn upgrade_skill(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    target_level: i64,
) -> Result<CharOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取技能升级配置"));
    };
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(char_id) = char_id_of(&char) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let current = char_i64(&char, "mainSkillLvl").unwrap_or(1);
    if target_level < 2 || target_level <= current {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    // 上限校验提前做：AllSkillLvlup 长度 = 可升级档位数（6 → 最高 7 级）。
    let Some(plan) = skill_upgrade_plan(package, &char_id, current, target_level) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    // 精英化前置：逐档校验目的等级的 UnlockCond.Phase。数据实测（2.7.71）：
    // 技能 2/3/4 级需 PHASE_0，5/6/7 级需 PHASE_1 ⇒ E0 干员最高只能升到 4 级。
    let evolve_phase = char_i64(&char, "evolvePhase").unwrap_or(0).max(0);
    if plan
        .phase_needs
        .iter()
        .any(|(_, need)| evolve_phase < *need)
    {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    if !costs_affordable(state, &plan.costs) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    pay_costs(state, &plan.costs)?;
    set_char_value(
        state,
        char_inst_id,
        "mainSkillLvl",
        Value::from(target_level),
    )?;
    // 任务事件：技能升级（UpgradeSkill）。
    crate::mission::on_upgrade_skill(state, package, target_level)?;
    Ok(CharOutcome::done(char_inst_id))
}

/// /charBuild/changeCharSkin：换装（默认皮/精二皮/已持有皮肤三种口径）。
pub fn change_char_skin(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    skin_id: &str,
) -> Result<CharOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验皮肤表"));
    };
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(char_id) = char_id_of(&char) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(skin) = package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    if skin.str("CharId") != Some(char_id.as_str()) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let is_default = skin_id == format!("{char_id}#1");
    let is_promotion =
        skin_id == format!("{char_id}#2") && char_i64(&char, "evolvePhase").unwrap_or(0) >= 2;
    let owned = state.contains(&["skin", "characterSkins", skin_id]);
    if !is_default && !is_promotion && !owned {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let changed = set_char_value(state, char_inst_id, "skin", string_value(skin_id))?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id,
    })
}

/// 升变（异格模板）解锁条件：`char_patch_table.UnlockConds[<templateId>].Conds[]` 的
/// `{StageId, CompleteState}` 必须全部满足（存档 dungeon.stages[stage].state ≥ 枚举值）。
/// 数据实测（2.7.71）：仅阿米娅两条——char_1001_amiya2 需 main_08-16 PASS(2)、
/// char_1037_amiya3 需 main_14-20 PASS(2)；无配置的模板一律放行。
fn template_unlocked(state: &mut PlayerState, package: &Package, template_id: &str) -> bool {
    let Some(record) = package.record(CHAR_PATCH_TABLE, "UnlockConds", template_id) else {
        return true;
    };
    let Some(list) = record.list("Conds") else {
        return true;
    };
    for index in 0..list.len() {
        let Some(cond) = list.table(index) else {
            continue;
        };
        let Some(stage_id) = cond.str("StageId").filter(|id| !id.is_empty()) else {
            continue;
        };
        let raw = cond.i64("CompleteState").unwrap_or(0);
        let need = match package.enum_name("enum__Torappu_PlayerBattleRank", raw) {
            Some("PASS") | Some("COMPLETE") => raw,
            Some(_) => 0,
            None => raw.max(0),
        };
        if need <= 0 {
            continue;
        }
        let saved = state
            .get_i64(&["dungeon", "stages", stage_id, "state"])
            .unwrap_or(0);
        if saved < need {
            return false;
        }
    }
    true
}

/// /charBuild/changeCharTemplate：切换异格模板（空串/自身 charId = 切回基础形态）。
/// 目标模板需先满足 `char_patch_table.UnlockConds`（如阿米娅近卫/医疗形态的对应主线通关）。
pub fn change_char_template(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    template_id: &str,
) -> Result<CharOutcome, RuleError> {
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(char_id) = char_id_of(&char) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    if template_id.is_empty() || template_id == char_id {
        // 切回基础形态：参考实现删字段（undef）；状态层无删除 API，写 null 让客户端按空值处理。
        let changed =
            set_char_value(state, char_inst_id, "currentTmpl", Value::Null)?;
        return Ok(CharOutcome {
            changed,
            result: 1,
            char_inst_id,
        });
    }
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验异格模板表"));
    };
    let Some(patch) = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let allowed = patch
        .list("TmplIds")
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.str(index))
                .any(|value| value == template_id)
        })
        .unwrap_or(false);
    if !allowed {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    if !template_unlocked(state, package, template_id) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let key = char_key(char_inst_id);
    let mut tmpls = match state.get(&["troop", "chars", key.as_str(), "tmpl"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let mut changed = false;
    if !tmpls.contains_key(template_id) {
        let mut entry = Map::new();
        entry.insert(
            "skinId".to_string(),
            char.get("skin").cloned().unwrap_or(Value::Null),
        );
        entry.insert(
            "defaultSkillIndex".to_string(),
            char.get("defaultSkillIndex")
                .cloned()
                .unwrap_or(Value::from(-1)),
        );
        entry.insert(
            "skills".to_string(),
            char.get("skills")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
        );
        entry.insert(
            "currentEquip".to_string(),
            char.get("currentEquip").cloned().unwrap_or(Value::Null),
        );
        entry.insert(
            "equip".to_string(),
            char.get("equip")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new())),
        );
        tmpls.insert(template_id.to_string(), Value::Object(entry));
        changed |= state.set_value(
            &["troop", "chars", key.as_str(), "tmpl"],
            Value::Object(tmpls),
        )?;
    }
    changed |= set_char_value(
        state,
        char_inst_id,
        "currentTmpl",
        string_value(template_id),
    )?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id,
    })
}

/// /charBuild/changeSkinSpState：皮肤动态立绘开关（skin.skinSp[skinId] = bool）。
pub fn change_skin_sp_state(
    state: &mut PlayerState,
    package: Option<&Package>,
    skin_id: &str,
    is_special: bool,
) -> Result<CharOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验皮肤表"));
    };
    if package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id).is_none() {
        return Ok(CharOutcome::empty(-1));
    }
    let mut skin_sp = match state.get(&["skin", "skinSp"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    skin_sp.insert(skin_id.to_string(), Value::Bool(is_special));
    let changed = state.set_value(&["skin", "skinSp"], Value::Object(skin_sp))?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

/// /charBuild/boostPotential：消耗潜能道具提升 1 级潜能。
pub fn boost_potential(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    item_id: &str,
    target_rank: i64,
) -> Result<CharOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取潜能配置"));
    };
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(char_id) = char_id_of(&char) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let max = record
        .i64("MaxPotentialLevel")
        .unwrap_or(DEFAULT_MAX_POTENTIAL)
        .max(1);
    let current = char_i64(&char, "potentialRank").unwrap_or(0);
    if current >= max {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let mut allowed: Vec<String> = Vec::new();
    for field in [
        "PotentialItemId",
        "ClassicPotentialItemId",
        "ActivityPotentialItemId",
    ] {
        if let Some(id) = record.str(field).filter(|id| !id.is_empty()) {
            allowed.push(id.to_string());
        }
    }
    allowed.push(FULL_POTENTIAL_VOUCHER.to_string());
    // 满潜能凭证是逐干员的真实道具（如 voucher_full_lava2），按 ItemType 放行（通用道具，任意干员可用）。
    if !allowed.iter().any(|allowed| allowed == item_id)
        && crate::item::item_type_name(package, item_id).as_deref() == Some(FULL_POTENTIAL_VOUCHER)
    {
        allowed.push(item_id.to_string());
    }
    if !allowed.iter().any(|allowed| allowed == item_id) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    if state.inventory_count(item_id) < 1 {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let target = target_rank.clamp(current + 1, max);
    state.inventory_add(item_id, -1)?;
    set_char_value(
        state,
        char_inst_id,
        "potentialRank",
        Value::from(target),
    )?;
    // 任务事件：提升潜能（BoostPotential 分支 1，按提升后的潜能等级判定）。
    crate::mission::on_boost_potential(state, package, target)?;
    Ok(CharOutcome::done(char_inst_id))
}

/// /charBuild/setCharVoiceLan：给指定实例设置语音语言（不存在的实例跳过）。
pub fn set_char_voice_lan(
    state: &mut PlayerState,
    char_list: &[i64],
    voice_lan: &str,
) -> Result<CharOutcome, RuleError> {
    let mut changed = false;
    for char_inst_id in char_list {
        if !state.contains(&["troop", "chars", char_key(*char_inst_id).as_str()]) {
            continue;
        }
        changed |= set_char_value(
            state,
            *char_inst_id,
            "voiceLan",
            string_value(voice_lan),
        )?;
    }
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

/// /charBuild/batchSetCharVoiceLan：全局语音设置（全体实例 + status + npcAudio）。
pub fn batch_set_char_voice_lan(
    state: &mut PlayerState,
    voice_lan: &str,
) -> Result<CharOutcome, RuleError> {
    let mut changed = false;
    let keys = state.object_keys(&["troop", "chars"]).unwrap_or_default();
    for key in keys {
        changed |= state.set_value(
            &["troop", "chars", key.as_str(), "voiceLan"],
            string_value(voice_lan),
        )?;
    }
    changed |= state.set_value(&["status", "globalVoiceLan"], string_value(voice_lan))?;
    let npcs = state.object_keys(&["npcAudio"]).unwrap_or_default();
    for key in npcs {
        changed |= state.set_value(
            &["npcAudio", key.as_str(), "npcShowAudioInfoFlag"],
            string_value(voice_lan),
        )?;
    }
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

/// /char/changeMarkStar：按 charId 设置星级标记（请求键 set，兼容 chrIdDict）。
pub fn change_mark_star(
    state: &mut PlayerState,
    marks: &Map<String, Value>,
) -> Result<CharOutcome, RuleError> {
    let mut changed = false;
    let keys = state.object_keys(&["troop", "chars"]).unwrap_or_default();
    for key in keys {
        let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
            continue;
        };
        let Some(mark) = marks.get(&char_id).and_then(Value::as_i64) else {
            continue;
        };
        changed |= state.set_value(
            &["troop", "chars", key.as_str(), "starMark"],
            Value::from(mark),
        )?;
    }
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

/// /charBuild/lockChar / sellChar：2.7 客户端已无锁定字段、官方已下架出售，校验后空操作。
pub fn validate_char_instances(
    state: &mut PlayerState,
    char_inst_ids: &[i64],
) -> Result<CharOutcome, RuleError> {
    for char_inst_id in char_inst_ids {
        if !state.contains(&["troop", "chars", char_key(*char_inst_id).as_str()]) {
            tracing::warn!(char_inst_id, "干员实例不存在（lockChar/sellChar 空操作跳过）");
        }
    }
    Ok(CharOutcome::empty(-1))
}
