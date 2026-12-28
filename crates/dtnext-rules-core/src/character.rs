pub use dtnext_data::tables::{
    CHARACTER_TABLE, CHAR_PATCH_TABLE, CHARS_CONTAINER, GAME_DATA_TABLE, PATCH_CHARS_CONTAINER,
    PATCH_INFOS_CONTAINER, SKINS_CONTAINER, SKIN_TABLE,
};
use crate::prelude::*;
use dtnext_data::List;
use crate::activity::stage_state;
use crate::stage::required_state;
use crate::favor::FAVOR_TABLE;

mod appearance;
pub use appearance::{require_skin_inventory, resolve_owned_skin};
mod profile;
pub use profile::{char_row, clear_skill_training, ProfileRef, ProfileRow, ProfileSlot, SkillEdit};

pub const AMIYA: &str = "char_002_amiya";
pub const AMIYA_GUARD: &str = "char_1001_amiya2";
const AMIYA_MEDIC: &str = "char_1037_amiya3";

pub fn base_char_id(id: &str) -> &str {
    match id {
        AMIYA_GUARD | AMIYA_MEDIC => AMIYA,
        _ => id,
    }
}

pub const PLAYER_AP_MAP: &str = "PlayerApMap";
pub const PLAYER_EXP_MAP: &str = "PlayerExpMap";

pub fn assist_rarity_limit(package: Option<&Package>) -> Vec<i64> {
    package
        .and_then(|package| package.root(GAME_DATA_TABLE))
        .and_then(|root| root.list("FriendAssistRarityLimit"))
        .and_then(|list| (0..list.len()).map(|i| list.i64(i)).collect())
        .unwrap_or_default()
}

pub fn character_rarity(record: &Record<'_>) -> Option<i64> {
    (record.class_name() == "clz_Torappu_CharacterData").then_some(())?;
    record.enum_value("Rarity").filter(|value| (0..6).contains(value))
}

pub fn char_rarity(package: &Package, char_id: &str) -> Option<i64> {
    character_rarity(&package.character(char_id)?)
}

pub fn max_potential_rank(record: &Record<'_>) -> Option<i64> {
    record.i64("MaxPotentialLevel")
        .filter(|n| *n >= 0)
}

pub struct OperatorProfession {
    pub code: &'static str,
    pub label: &'static str,
    pub ticket: &'static str,
}

impl OperatorProfession {
    // 保全派驻战术配置和集成战略第五主题的抽券顺序。
    pub const ALL: [Self; 8] = [
        Self { code: "PIONEER", label: "先锋", ticket: "pioneer" },
        Self { code: "WARRIOR", label: "近卫", ticket: "warrior" },
        Self { code: "TANK", label: "重装", ticket: "tank" },
        Self { code: "SNIPER", label: "狙击", ticket: "sniper" },
        Self { code: "CASTER", label: "术师", ticket: "caster" },
        Self { code: "SUPPORT", label: "辅助", ticket: "support" },
        Self { code: "MEDIC", label: "医疗", ticket: "medic" },
        Self { code: "SPECIAL", label: "特种", ticket: "special" },
    ];

    pub fn by_code(code: &str) -> Option<&'static Self> {
        Self::ALL.iter().find(|role| role.code == code)
    }

    pub fn by_label(label: &str) -> Option<&'static Self> {
        Self::ALL.iter().find(|role| role.label == label)
    }

    pub fn is_ticket(suffix: &str) -> bool {
        Self::ALL.iter().any(|role| role.ticket == suffix)
    }
}

pub fn profession_from_mask(package: &Package, value: i64) -> Option<&str> {
    if !u64::try_from(value).ok()?.is_power_of_two() {
        return None;
    }
    package.enum_name(dtnext_data::enums::PROFESSION_CATEGORY, value)
}

pub fn record_profession<'a>(package: &'a Package, record: &dtnext_data::Record<'_>) -> Option<&'a str> {
    profession_from_mask(package, record.i64("Profession")?)
}

pub fn char_profession(package: &Package, char_id: &str) -> Option<String> {
    let record = package.character_or_patch(char_id)?;
    record_profession(package, &record).map(str::to_owned)
}

pub fn load_max_favor(package: &Package) -> Option<i64> {
    package.root(FAVOR_TABLE)?.i64("MaxFavor").filter(|value| *value > 0)
}

pub fn phase_max_level(phases: List<'_>, phase: impl TryInto<usize>) -> Option<i64> {
    phases.table(phase.try_into().ok()?)?.i64("MaxLevel").filter(|&n| n > 0)
}

pub fn level_cap(package: &Package, id: &str, phase: i64) -> Option<i64> {
    phase_max_level(package.character(id)?.list("Phases")?, phase)
}

pub fn grade(operator: dtnext_state::ObjectRow<'_>) -> (i64, i64) {
    (operator.get_i64_or_zero("evolvePhase").max(0), operator.get_i64("level").unwrap_or(1))
}

fn required_grade(condition: Record<'_>) -> Option<(i64, i64)> {
    Some((condition.enum_value("Phase")?, condition.i64("Level")?))
}

pub fn skill_unlock_requirement(skill: &Record<'_>) -> Option<(i64, i64)> {
    required_grade(skill.table("InitialUnlockCond")?)
}

pub fn upgrade_requirement(entry: Record<'_>) -> Option<(i64, i64)> {
    required_grade(entry.table("UnlockCond")?)
}

pub fn unlocked_upgrades<'a>(
    entries: impl Iterator<Item = Record<'a>>,
    grade: (i64, i64),
) -> Option<i64> {
    let mut count = 0;
    for entry in entries {
        if grade < upgrade_requirement(entry)? {
            break;
        }
        count += 1;
    }
    Some(count)
}

pub fn main_skill_cap(character: Record<'_>, grade: (i64, i64)) -> Option<i64> {
    Some(1 + unlocked_upgrades(character.records("AllSkillLvlup"), grade)?)
}

pub fn official_skills(package: &Package, char_id: &str) -> Vec<(String, i64)> {
    let record = some_or!(package.character(char_id), return Vec::new());
    record.records("Skills").filter_map(|skill| {
        let (phase, _) = skill_unlock_requirement(&skill)?;
        Some((skill.nonempty_str("SkillId")?.to_owned(), phase))
    }).collect()
}

pub fn char_key(inst: i64) -> String {
    inst.to_string()
}

pub fn char_object(
    state: &mut PlayerState,
    char_inst_id: i64,
) -> Option<Map<String, Value>> {
    let key = char_key(char_inst_id);
    match state.get(&["troop", "chars", &key])? {
        Value::Object(operator) => Some(operator),
        _ => None,
    }
}

pub fn patch_default_skin(package: &Package, base: &str, template: &str) -> Option<String> {
    if let Some(skin) = package.list(SKIN_TABLE, "BuildinPatchMap", base)
        .and_then(|entries| entries.find_by_str("Key", template)?.str("Value"))
    {
        return Some(skin.to_owned());
    }

    // 部分内容包不带内置皮肤映射，退回到实际皮肤表中的同模板立绘。
    ["#2", "#1"].into_iter().find_map(|suffix| {
        let id = format!("{template}{suffix}");
        let skin = package.skin(&id)?;
        (skin.str("CharId") == Some(base) && skin.str("TmplId") == Some(template)).then_some(id)
    })
}

pub fn built_in_skin_allowed(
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
    package.list(SKIN_TABLE, "BuildinEvolveMap", base).is_some_and(|entries| {
        entries.records().any(|entry| {
            entry.i64("Key").is_some_and(|required| required <= phase)
                && entry.str("Value") == Some(skin_id)
        })
    })
}

/// 首次解锁按目标职业初始化，避免继承其他职业的技能、专精和模组。
pub fn initial_template_profile(
    package: &Package,
    char: &Map<String, Value>,
    base: &str,
    template: &str,
) -> Option<Map<String, Value>> {
    let definition = if template == base {
        package.character(base)?
    } else {
        package.character_patch(template)?
    };
    let phase = char.field_i64("evolvePhase").unwrap_or(0);
    let level = char.field_i64("level").unwrap_or(1);
    let skills = definition.list("Skills")?;
    let mut initial_skills = Vec::with_capacity(skills.len());
    for index in 0..skills.len() {
        let skill = skills.table(index)?;
        let skill_id = skill.nonempty_str("SkillId")?;
        let required = skill_unlock_requirement(&skill)?;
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
    let mut modules = crate::equipment::char_equips(package, base);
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
        if let Some(existing) = char.field_array("skills") {
            for skill in &mut initial_skills {
                if let Some(previous) = existing.iter().find(|item| item.get("skillId") == skill.get("skillId")) {
                    *skill = previous.clone();
                }
            }
        }
        if let Some(existing) = char.field_str("skin").filter(|id| !id.is_empty()) {
            if package.skin(existing).is_some_and(|skin| {
                skin.str("CharId") == Some(base)
                    && skin.nonempty_str("TmplId").unwrap_or(base) == base
            }) {
                skin_id = existing.to_string();
            }
        }
        if let Some(existing) = char.field_object("equip") {
            for (id, value) in existing {
                if equips.contains_key(id) {
                    equips.insert(id.clone(), value.clone());
                }
            }
        }
    }
    let mut default_skill = initial_skills.iter()
        .position(|skill| skill.field_i64("unlock") == Some(1))
        .map(|index| index as i64).unwrap_or(-1);
    if template == base {
        if let Some(saved) = char.field_i64("defaultSkillIndex").filter(|index| *index >= 0) {
            if initial_skills.get(saved as usize)
                .is_some_and(|skill| skill.field_i64("unlock") == Some(1)) {
                default_skill = saved;
            }
        }
    }
    let selected_equip = if template == base {
        char.field_str("currentEquip")
            .filter(|id| equips.get(*id).is_some_and(|value| value.field_i64("locked") == Some(0)))
            .map(str::to_string)
    } else { None }.or_else(|| equips.iter()
        .find(|(_, value)| value.field_i64("locked") == Some(0))
        .map(|(id, _)| id.clone()));
    Some(Map::from_iter([
        ("skinId".into(), Value::String(skin_id)),
        ("defaultSkillIndex".into(), Value::from(default_skill)),
        ("skills".into(), Value::Array(initial_skills)),
        ("currentEquip".into(), Value::from(selected_equip)),
        ("equip".into(), Value::Object(equips)),
    ]))
}

/// 2.7.71 中仅阿米娅有升变条件，近卫和医疗分别要求 main_08-16 和 main_14-20 达到 PASS(2)。
pub fn template_unlocked(
    state: &mut PlayerState,
    package: &Package,
    template_id: &str,
) -> bool {
    let record = some_or!(package.record(CHAR_PATCH_TABLE, "UnlockConds", template_id), return true);
    let Some(list) = record.table_list_or_empty("Conds") else { return false };
    for index in 0..list.len() {
        let Some(cond) = list.table(index) else { return false };
        let Some(stage_id) = cond.nonempty_str("StageId") else { return false };
        let Some(need) = required_state(package, &cond) else { return false };
        if need > 0 && stage_state(state, stage_id) < need {
            return false;
        }
    }
    true
}

pub fn cost_items(package: &Package, list: List<'_>) -> RuleResult<Vec<RewardBundle>> {
    RewardBundle::try_from_list(package, list)
        .map_err(|error| RuleError::internal(format!("干员消耗条目无效 {error:?}")))
}

pub fn set_char_value(
    state: &mut PlayerState,
    char_inst_id: i64,
    name: &str,
    value: Value,
) -> RuleResult<bool> {
    let key = char_key(char_inst_id);
    Ok(state.set_value(&["troop", "chars", key.as_str(), name], value)?)
}

pub fn costs_affordable(state: &mut PlayerState, costs: &[RewardBundle]) -> bool {
    crate::item::first_shortage(
        state, costs.iter().map(|item| (item.id.as_str(), item.item_type == "GOLD", item.count)),
    ).is_none()
}

pub fn pay_costs(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    costs: &[RewardBundle],
) -> RuleResult {
    crate::item::pay_materials(
        state, Some((package, now)),
        costs.iter().map(|cost| (cost.id.as_str(), cost.item_type == "GOLD", cost.count)),
    )
}
