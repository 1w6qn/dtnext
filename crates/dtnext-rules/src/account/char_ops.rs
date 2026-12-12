//! charBuild 基础养成端点（切片 50）：默认技能 / 技能等级 / 皮肤 / 模组模板 / 皮肤特殊态 /
//! 潜能 / 语音 / 星级标记 / 锁定与出售（空操作）。
//!
//! 语义依据为客户端模型、内容包与各路由审计；参考实现只作行为线索：
//! - setDefaultSkill：索引 -1 或指向当前职业的已解锁技能；沿用本体或 tmpl 节点；
//! - upgradeSkill：AllSkillLvlup 逐档累计 LvlUpCost 扣费，target 必须 > 当前等级，且每档须满足
//!   该档 UnlockCond.Phase 的精英化前置（2/3/4 级需 PHASE_0，5/6/7 级需 PHASE_1，即 E0 最高 4 级）；
//! - changeCharSkin：同时校验 CharId、TmplId；默认皮及阶段皮由 Buildin*Map 决定，
//!   其他皮肤必须有正的拥有数量；写入实际生效职业的 skin/skinId；
//! - changeCharTemplate：模板必须登记在 char_patch_table.Infos[charId].TmplIds；首次切到某模板
//!   时由 PatchChars 的技能和 BuildinPatchMap 的皮肤初始化；基础职业已有模板时保留其布局；
//!   专精进行中或待领取时不允许实际换职业，防止训练目标随 currentTmpl 漂移；
//! - changeSkinSpState：皮肤必须存在，写 skin.skinSp[skinId] = bool；
//! - boostPotential：普通信物只升一级；通用职业信物匹配星级/职业并按常量表扣数量；
//!   私人信件按 FullPotentialCharacters 绑定干员，一件升至满潜，不能跨干员或跳级滥用；
//! - setCharVoiceLan：全量预检枚举与每个实例可用语种；batchSetCharVoiceLan 保留不提供
//!   目标语种的干员/NPC设置，仅更新支持者，并写 status.globalVoiceLan；
//! - changeMarkStar：预检全部值为 0/1，再按 charId 写 starMark（请求键 set，兼容 chrIdDict）；
//! - lockChar / sellChar：2.7 客户端数据模型无 locked 字段、官方已下架出售，均为校验空操作。
use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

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
/// 满潜私人信件的物品类型；具体 ID 通过 FullPotentialCharacters 绑定干员。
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

pub(crate) fn cost_items<'a>(
    package: &'a Package,
    list: List<'a>,
) -> impl Iterator<Item = CharCostItem> + 'a {
    (0..list.len()).filter_map(move |index| {
        let item = list.table(index)?;
        let count = item.i64("Count").unwrap_or(0);
        (count > 0).then(|| CharCostItem {
            id: item.str("Id").unwrap_or_default().to_owned(),
            ty: package
                .enum_name(ITEM_TYPE_ENUM, item.i64("Type").unwrap_or(0))
                .unwrap_or("MATERIAL")
                .to_owned(),
            count,
        })
    })
}

pub(crate) fn merge_costs(
    costs: &mut Vec<CharCostItem>,
    additions: impl IntoIterator<Item = CharCostItem>,
) {
    for item in additions {
        if let Some(existing) = costs
            .iter_mut()
            .find(|existing| existing.id == item.id && existing.ty == item.ty)
        {
            if let Some(total) = existing.count.checked_add(item.count) {
                existing.count = total;
                continue;
            }
        }
        // 过大时保留两项，交给合计余额检查拒绝，避免饱和后误判足额。
        costs.push(item);
    }
}

pub(crate) fn char_key(inst: i64) -> String {
    inst.to_string()
}

pub(crate) fn char_object(
    state: &mut PlayerState,
    char_inst_id: i64,
) -> Option<Map<String, Value>> {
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
    Ok(state.set_value(&["troop", "chars", key.as_str(), name], value)?)
}

/// 原生 PlayerCharacter 的技能与外观可能保存在当前职业的 PlayerCharPatch 中。
/// 基础职业已有 tmpl[charId] 时沿用该位置，不能另写一份不生效的本体字段。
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

/// Buildin*Map 的值是 list_dict，不是 list_clz；索引 record_list 只支持有 class
/// 元数据的容器，因此必须从根记录读取两层字典，不能把 None 当成没有内置皮肤。
fn built_in_skin_entries<'a>(
    package: &'a Package,
    field: &str,
    base: &str,
) -> Option<dtnext_data::List<'a>> {
    let root = package.root_record(SKIN_TABLE, "clz_Torappu_SkinTable")?;
    let rows = root.list(field)?;
    (0..rows.len()).find_map(|index| {
        let row = rows.table(index)?;
        (row.str("Key") == Some(base)).then(|| row.list("Value"))?
    })
}

pub(crate) fn patch_default_skin(package: &Package, base: &str, template: &str) -> Option<String> {
    if let Some(skin) = built_in_skin_entries(package, "BuildinPatchMap", base).and_then(|entries| {
        (0..entries.len()).find_map(|index| {
            let entry = entries.table(index)?;
            (entry.str("Key") == Some(template)).then(|| entry.str("Value").map(str::to_string))?
        })
    }) {
        return Some(skin);
    }

    // 部分内容包不带内置皮肤映射，退回到实际皮肤表中的同模板立绘。
    ["#2", "#1"].into_iter().find_map(|suffix| {
        let id = format!("{template}{suffix}");
        let skin = package.record(SKIN_TABLE, SKINS_CONTAINER, &id)?;
        (skin.str("CharId") == Some(base) && skin.str("TmplId") == Some(template)).then_some(id)
    })
}

fn built_in_skin_allowed(
    package: &Package,
    base: &str,
    template: &str,
    phase: i64,
    skin_id: &str,
) -> bool {
    if template != base {
        return patch_default_skin(package, base, template).as_deref() == Some(skin_id);
    }
    if skin_id == format!("{base}#1") {
        return true;
    }
    built_in_skin_entries(package, "BuildinEvolveMap", base).is_some_and(|entries| {
        (0..entries.len()).any(|index| {
            entries.table(index).is_some_and(|entry| {
                entry.i64("Key").is_some_and(|required| required <= phase)
                    && entry.str("Value") == Some(skin_id)
            })
        })
    })
}

/// 只在首次解锁职业且缺少节点时初始化。技能和皮肤来自目标职业内容定义，
/// 不把另一职业的技能、专精或模组复制到新节点。
pub(crate) fn initial_template_profile(
    package: &Package,
    char: &Map<String, Value>,
    base: &str,
    template: &str,
) -> Option<Map<String, Value>> {
    let definition = if template == base {
        package.record(CHARACTER_TABLE, CHARS_CONTAINER, base)?
    } else {
        package.record(CHAR_PATCH_TABLE, "PatchChars", template)?
    };
    let phase = char_i64(char, "evolvePhase").unwrap_or(0);
    let level = char_i64(char, "level").unwrap_or(1);
    let skills = definition.list("Skills")?;
    let mut initial_skills = Vec::with_capacity(skills.len());
    for index in 0..skills.len() {
        let skill = skills.table(index)?;
        let skill_id = skill.str("SkillId").filter(|id| !id.is_empty())?;
        let condition = skill.table("InitialUnlockCond").or_else(|| skill.table("UnlockCond"));
        let required = (
            condition.and_then(|cond| cond.i64("Phase")).unwrap_or(0),
            condition.and_then(|cond| cond.i64("Level")).unwrap_or(1),
        );
        initial_skills.push(json!({
            "skillId": skill_id, "unlock": i64::from((phase, level) >= required),
            "state": 0, "specializeLevel": 0, "completeUpgradeTime": -1,
        }));
    }
    let mut skin_id = if template == base {
        format!("{base}#1")
    } else {
        patch_default_skin(package, base, template)?
    };
    let mut equips = Map::new();
    let mut modules = crate::equip::catalog::char_equips(package, base);
    modules.sort_by(|left, right| left.id.cmp(&right.id));
    for info in modules {
        if info.template_id != template {
            continue;
        }
        let visible = phase >= info.show_phase;
        let locked = !visible || !info.free_unlock();
        equips.insert(info.id, json!({
            "hide": i64::from(!visible), "locked": i64::from(locked), "level": 1,
        }));
    }
    // 基础职业从旧本体迁入时只保留本体已有的对应数据，不丢专精和装备进度。
    if template == base {
        if let Some(existing) = char.get("skills").and_then(Value::as_array) {
            for skill in &mut initial_skills {
                if let Some(previous) = existing.iter().find(|item| item.get("skillId") == skill.get("skillId")) {
                    *skill = previous.clone();
                }
            }
        }
        if let Some(existing) = char.get("skin").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            if package.record(SKIN_TABLE, SKINS_CONTAINER, existing).is_some_and(|skin| {
                skin.str("CharId") == Some(base)
                    && skin.str("TmplId").filter(|id| !id.is_empty()).unwrap_or(base) == base
            }) {
                skin_id = existing.to_string();
            }
        }
        if let Some(existing) = char.get("equip").and_then(Value::as_object) {
            for (id, value) in existing {
                if equips.contains_key(id) {
                    equips.insert(id.clone(), value.clone());
                }
            }
        }
    }
    let mut default_skill = initial_skills.iter()
        .position(|skill| skill.get("unlock").and_then(Value::as_i64) == Some(1))
        .map(|index| index as i64).unwrap_or(-1);
    if template == base {
        if let Some(saved) = char_i64(char, "defaultSkillIndex").filter(|index| *index >= 0) {
            if initial_skills.get(saved as usize)
                .is_some_and(|skill| skill.get("unlock").and_then(Value::as_i64) == Some(1)) {
                default_skill = saved;
            }
        }
    }
    let selected_equip = if template == base {
        char.get("currentEquip").and_then(Value::as_str)
            .filter(|id| equips.get(*id).is_some_and(|value| value.get("locked").and_then(Value::as_i64) == Some(0)))
            .map(str::to_string)
    } else { None }.or_else(|| equips.iter()
        .find(|(_, value)| value.get("locked").and_then(Value::as_i64) == Some(0))
        .map(|(id, _)| id.clone()));
    Some(json!({
        "skinId": skin_id, "defaultSkillIndex": default_skill, "skills": initial_skills,
        "currentEquip": selected_equip, "equip": equips,
    }).as_object()?.clone())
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
        merge_costs(&mut merged, cost_items(package, costs));
    }
    Some(SkillUpgradePlan {
        costs: merged,
        phase_needs,
    })
}

pub(crate) fn costs_affordable(state: &mut PlayerState, costs: &[CharCostItem]) -> bool {
    crate::item::first_shortage(
        state, costs.iter().map(|item| (item.id.as_str(), item.ty == "GOLD", item.count)),
    ).is_none()
}

/// 扣减材料（先校验后扣，避免半途失败）。
pub(crate) fn pay_costs(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    costs: &[CharCostItem],
) -> Result<(), RuleError> {
    crate::item::pay_materials(
        state, Some((package, now)),
        costs.iter().map(|cost| (cost.id.as_str(), cost.ty == "GOLD", cost.count)),
    )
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
    let Some((_, template, profile)) = active_profile(&char) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let skills = profile.get("skills").and_then(Value::as_array);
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
    let changed = set_profile_value(
        state,
        char_inst_id,
        &char,
        template.as_deref(),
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
    now: i64,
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
    if crate::special_operator::is_special_operator(package, &char_id) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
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
    pay_costs(state, package, now, &plan.costs)?;
    set_char_value(
        state,
        char_inst_id,
        "mainSkillLvl",
        Value::from(target_level),
    )?;
    // 任务事件：技能升级（UpgradeSkill）。
    crate::mission::on_upgrade_skill(state, package, target_level)?;
    crate::mission::collection::record_operator(
        state,
        package,
        now,
        char_inst_id,
        crate::mission::collection::OperatorEvent::Skill { previous: current },
    )?;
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
    let Some((target_id, template, _)) = active_profile(&char) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(skin) = package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let skin_template = skin.str("TmplId").filter(|id| !id.is_empty()).unwrap_or(&char_id);
    if skin.str("CharId") != Some(char_id.as_str()) || skin_template != target_id {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let built_in = built_in_skin_allowed(
        package, &char_id, &target_id, char_i64(&char, "evolvePhase").unwrap_or(0), skin_id,
    );
    let owned = state.get_i64(&["skin", "characterSkins", skin_id]).unwrap_or(0) > 0;
    if !built_in && !owned {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let changed = set_profile_value(
        state, char_inst_id, &char, template.as_deref(),
        if template.is_some() { "skinId" } else { "skin" }, string_value(skin_id),
    )?;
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
pub(crate) fn template_unlocked(
    state: &mut PlayerState,
    package: &Package,
    template_id: &str,
) -> bool {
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

pub(crate) fn eligible_template_notices(state: &mut PlayerState, package: &Package) -> Vec<(i64, String, String, bool)> {
    let Some(chars) = package.keys(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER) else { return Vec::new() };
    let mut result = Vec::new();
    for char_id in chars {
        // 通知仅需两个标量，不能为每次账号同步物化全队的技能、装备与皮肤。
        // 保留存档顺序和原始键（可能是 "001"）；首个可解析键若非正数仍跳过此干员。
        let Some((inst, key)) = state.find_map_str_field(&["troop", "chars"], "charId", |key, id| {
            if id != char_id { return None; }
            Some((key.parse::<i64>().ok()?, key.to_owned()))
        }).filter(|(inst, _)| *inst > 0) else { continue };
        let Some(templates) = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id)
            .and_then(|row| row.list("TmplIds")) else { continue };
        let current = state.get_str(&["troop", "chars", &key, "currentTmpl"]);
        for id in (0..templates.len()).filter_map(|i| templates.str(i)).filter(|&id| id != char_id) {
            if template_unlocked(state, package, id) {
                let changed = current.as_deref() == Some(id);
                result.push((inst,char_id.clone(),id.to_owned(),changed));
            }
        }
    }
    result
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
    let target = if template_id.is_empty() { char_id.as_str() } else { template_id };
    let current = char.get("currentTmpl").and_then(Value::as_str)
        .filter(|id| !id.is_empty()).unwrap_or(&char_id);
    if target != current {
        let training = state.get(&["building", "rooms", "TRAINING"]);
        let pending = training.as_ref().and_then(Value::as_object).is_some_and(|rooms| {
            rooms.values().any(|room| {
                let trainee = room.get("trainee");
                trainee.and_then(|value| value.get("charInstId")).and_then(Value::as_i64) == Some(char_inst_id)
                    && matches!(trainee.and_then(|value| value.get("state")).and_then(Value::as_i64), Some(1 | 2))
            })
        });
        if pending {
            return Err(RuleError::bad_request("专精训练中或待领取时不能切换职业"));
        }
    }
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验异格模板表"));
    };
    let Some(patch) = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id) else {
        if target == char_id {
            let changed = set_char_value(state, char_inst_id, "currentTmpl", Value::Null)?;
            return Ok(CharOutcome { changed, result: 1, char_inst_id });
        }
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let allowed = patch
        .list("TmplIds")
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.str(index))
                .any(|value| value == target)
        })
        .unwrap_or(false);
    if !allowed {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    if !template_unlocked(state, package, target) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let mut tmpls = match char.get("tmpl") {
        Some(Value::Object(map)) => map.clone(),
        None | Some(Value::Null) => Map::new(),
        _ => return Err(RuleError::internal("干员职业模板记录损坏")),
    };
    for id in [char_id.as_str(), target] {
        if let Some(existing) = tmpls.get(id) {
            if !existing.is_object() {
                return Err(RuleError::internal("干员职业模板节点损坏"));
            }
        } else {
            let Some(mut entry) = initial_template_profile(package, &char, &char_id, id) else {
                return Err(RuleError::internal(format!("缺少职业初始化数据: {id}")));
            };
            if char_id == crate::char_growth::AMIYA_CASTER && id == char_id.as_str() {
                // 初始化保留旧本体的装备进度，但不能沿用精二前的基础模组占位状态。
                let infos = crate::equip::catalog::char_equips(package, &char_id);
                let evolve = char_i64(&char, "evolvePhase").unwrap_or(0);
                crate::char_growth::reconcile_amiya_caster_profile(
                    &mut entry,
                    char.get("currentEquip"),
                    evolve,
                    &infos,
                );
            }
            tmpls.insert(id.to_string(), Value::Object(entry));
        }
    }
    let mut changed = set_char_value(state, char_inst_id, "tmpl", Value::Object(tmpls))?;
    changed |= set_char_value(
        state,
        char_inst_id,
        "currentTmpl",
        string_value(target),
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
    let Some(skin) = package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id) else {
        return Ok(CharOutcome::empty(-1));
    };
    if !["DynIllustId", "SpDynIllustId"]
        .iter()
        .any(|field| skin.str(field).is_some_and(|asset| !asset.is_empty()))
    {
        return Ok(CharOutcome::empty(-1));
    }
    if state.get_i64(&["skin", "characterSkins", skin_id]).unwrap_or(0) <= 0 {
        let Some(char_id) = skin.str("CharId").filter(|id| !id.is_empty()) else {
            return Ok(CharOutcome::empty(-1));
        };
        let target = skin.str("TmplId").filter(|id| !id.is_empty()).unwrap_or(char_id);
        let owned_builtin = state.object_keys(&["troop", "chars"]).unwrap_or_default().iter().any(|inst| {
            let Some(character) = inst.parse().ok().and_then(|inst| char_object(state, inst)) else {
                return false;
            };
            let phase = char_i64(&character, "evolvePhase").unwrap_or(0);
            char_id_of(&character).as_deref() == Some(char_id)
                && built_in_skin_allowed(package, char_id, target, phase, skin_id)
                && (target == char_id || template_unlocked(state, package, target))
        });
        if !owned_builtin {
            return Ok(CharOutcome::empty(-1));
        }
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

pub(crate) fn max_potential_rank(record: &Record<'_>) -> i64 {
    record
        .i64("MaxPotentialLevel")
        .unwrap_or(DEFAULT_MAX_POTENTIAL)
        .max(1)
}

pub(crate) fn potential_ranks(
    state: &mut PlayerState,
    package: &Package,
    inst_id: i64,
) -> Option<(i64, i64)> {
    let character = char_object(state, inst_id)?;
    let char_id = char_id_of(&character)?;
    let record = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)?;
    Some((
        char_i64(&character, "potentialRank").unwrap_or(0),
        max_potential_rank(&record),
    ))
}

pub fn boost_potential(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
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
    let max = max_potential_rank(&record);
    let current = char_i64(&char, "potentialRank").unwrap_or(0);
    if current >= max {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let personal_tokens = [
        "PotentialItemId",
        "ClassicPotentialItemId",
        "ActivityPotentialItemId",
    ]
    .into_iter()
    .filter_map(|field| record.str(field).filter(|id| !id.is_empty()));
    let available_letter = package
        .record("item_table", crate::depot::FULL_POTENTIAL_CONTAINER, &char_id)
        .filter(|entry| entry.i64("Ts").is_some_and(|start| start <= now))
        .and_then(|entry| entry.str("ItemId"));
    let full_voucher =
        crate::item::item_type_name(package, item_id).as_deref() == Some(FULL_POTENTIAL_VOUCHER);
    let mut count = 1;
    let target = if full_voucher {
        if available_letter != Some(item_id) || target_rank != max {
            return Ok(CharOutcome::empty(char_inst_id));
        }
        max
    } else {
        if available_letter.is_some() || target_rank != current + 1 {
            return Ok(CharOutcome::empty(char_inst_id));
        }
        if !personal_tokens.clone().any(|allowed| allowed == item_id) {
            // 原生 bool 未编码即为 false；未声明此能力的未知记录也不开放通用信物。
            if record.bool("CanUseGeneralPotentialItem") != Some(true) {
                return Ok(CharOutcome::empty(char_inst_id));
            }
            // 通用职业信物按星级和职业双重匹配；每级用量来自官方常量表。
            let rarity = record.i64("Rarity").unwrap_or(-1);
            let profession = record.i64("Profession").and_then(|value| {
                if record.pos() == 0 {
                    // 自定义 JSON 保留原先的类别序号语义。
                    return package.enum_name("enum__Torappu_ProfessionCategory", value);
                }
                // 原生 FlatBuffer 存的是 ProfessionID 的单一位，不是类别序号。
                let mask = u64::try_from(value).ok().filter(|mask| mask.is_power_of_two())?;
                package.enum_name("enum__Torappu_ProfessionID", i64::from(mask.trailing_zeros()))
            });
            let common = package
                .root_record("item_table", "clz_Torappu_InventoryData")
                .and_then(|root| root.list("PotentialItems"))
                .is_some_and(|rarities| {
                    (0..rarities.len()).any(|index| {
                        let Some(row) = rarities.table(index) else {
                            return false;
                        };
                        if row.i64("Key") != Some(rarity) {
                            return false;
                        }
                        row.list("Value").is_some_and(|items| {
                            (0..items.len()).any(|index| {
                                items.table(index).is_some_and(|entry| {
                                    profession.is_some()
                                        && entry.str("Key") == profession
                                        && entry.str("Value") == Some(item_id)
                                })
                            })
                        })
                    })
                });
            if !common {
                return Ok(CharOutcome::empty(char_inst_id));
            }
            let Some(required) = package
                .root_record("gamedata_const", "clz_Torappu_GameDataConsts")
                .and_then(|root| root.i64("CommonPotentialLvlUpCount"))
                .filter(|value| *value > 0)
            else {
                return Ok(CharOutcome::empty(char_inst_id));
            };
            count = required;
        }
        current + 1
    };
    let mut prepared = state.fork();
    if record.str("ActivityPotentialItemId") == Some(item_id)
        && crate::item::item_type_name(package, item_id).as_deref() == Some("ACTIVITY_POTENTIAL")
        && prepared
            .get_i64(&["consumable", item_id, "", "count"])
            .unwrap_or(0)
            >= count
    {
        crate::item::Resource::of("ACTIVITY_POTENTIAL", item_id, None)
            .debit(&mut prepared, Some((package, now)), item_id, count)?;
    } else if prepared.inventory_count(item_id) >= count {
        crate::item::Resource::Inventory(item_id).debit(&mut prepared, Some((package, now)), item_id, count)?;
    } else {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    if full_voucher {
        // 启封时一并消耗这名干员剩余的个人信物。
        for token in personal_tokens {
            let count = prepared.inventory_count(token);
            if count > 0 {
                crate::item::Resource::Inventory(token).debit(&mut prepared, Some((package, now)), token, count)?;
            }
            let count = prepared
                .get_i64(&["consumable", token, "", "count"])
                .unwrap_or(0);
            if count > 0 {
                crate::item::Resource::of("ACTIVITY_POTENTIAL", token, None)
                    .debit(&mut prepared, Some((package, now)), token, count)?;
            }
        }
    }
    set_char_value(&mut prepared, char_inst_id, "potentialRank", Value::from(target))?;
    crate::mission::on_boost_potential(&mut prepared, package, target)?;
    *state = prepared;
    Ok(CharOutcome::done(char_inst_id))
}

fn validate_voice_language(voice_lan: &str) -> Result<(), RuleError> {
    if voice_lan == "NONE" || !crate::home::VOICE_LANGS.contains(&voice_lan) {
        return Err(RuleError::bad_request(format!("非法语种：{voice_lan}")));
    }
    Ok(())
}

/// /charBuild/setCharVoiceLan：先校验整批实例及其可用语种，再应用，不能部分写入。
pub fn set_char_voice_lan(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_list: &[i64],
    voice_lan: &str,
) -> Result<CharOutcome, RuleError> {
    validate_voice_language(voice_lan)?;
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法校验干员语音"))?;
    for char_inst_id in char_list {
        let character = char_object(state, *char_inst_id)
            .ok_or_else(|| RuleError::bad_request(format!("干员实例不存在：{char_inst_id}")))?;
        let char_id = char_id_of(&character)
            .ok_or_else(|| RuleError::internal("干员实例缺少 charId"))?;
        if !crate::home::npc_voice_available(package, &char_id, voice_lan) {
            return Err(RuleError::bad_request(format!("干员 {char_id} 不提供语种 {voice_lan}")));
        }
    }
    let mut changed = false;
    for char_inst_id in char_list {
        changed |= set_char_value(state, *char_inst_id, "voiceLan", string_value(voice_lan))?;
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
    package: Option<&Package>,
    voice_lan: &str,
) -> Result<CharOutcome, RuleError> {
    validate_voice_language(voice_lan)?;
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法校验干员语音"))?;
    let mut changed = false;
    let mut keys = state.object_keys(&["troop", "chars"]).unwrap_or_default();
    keys.sort();
    for key in keys {
        let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
            continue;
        };
        if !crate::home::npc_voice_available(package, &char_id, voice_lan) {
            continue;
        }
        changed |= state.set_value(
            &["troop", "chars", key.as_str(), "voiceLan"],
            string_value(voice_lan),
        )?;
    }
    changed |= state.set_value(&["status", "globalVoiceLan"], string_value(voice_lan))?;
    let mut npcs = state.object_keys(&["npcAudio"]).unwrap_or_default();
    npcs.sort();
    for key in npcs {
        if !crate::home::npc_audio_known(package, &key)
            || !crate::home::npc_voice_available(package, &key, voice_lan) {
            continue;
        }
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
    if marks.values().any(|value| !matches!(value.as_i64(), Some(0 | 1))) {
        return Err(RuleError::bad_request("星标值必须为整数 0 或 1"));
    }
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
            tracing::warn!(
                char_inst_id,
                "干员实例不存在（lockChar/sellChar 空操作跳过）"
            );
        }
    }
    Ok(CharOutcome::empty(-1))
}
