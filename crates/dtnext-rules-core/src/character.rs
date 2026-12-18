//! 干员职业、技能、信赖上限与升变形态查询。

use dtnext_data::{List, Package};
use crate::favor::{FAVOR_CLASS, FAVOR_TABLE};
use crate::{RuleError, reward::ITEM_TYPE_ENUM};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

pub const CHARACTER_TABLE: &str = "character_table";
pub const CHARS_CONTAINER: &str = "Characters";
pub const SKIN_TABLE: &str = "skin_table";
pub const SKINS_CONTAINER: &str = "CharSkins";
pub const CHAR_PATCH_TABLE: &str = "char_patch_table";
pub const PATCH_CHARS_CONTAINER: &str = "PatchChars";
pub const PATCH_INFOS_CONTAINER: &str = "Infos";
pub const GAME_DATA_TABLE: &str = "gamedata_const";
pub const GAME_DATA_CLASS: &str = "clz_Torappu_GameDataConsts";
pub const PLAYER_AP_MAP: &str = "PlayerApMap";
pub const PLAYER_EXP_MAP: &str = "PlayerExpMap";

/// 2.7.71 的 FriendAssistRarityLimit 首槽最多五星，其余两槽不限。
const DEFAULT_ASSIST_RARITY_LIMIT: [i64; 3] = [4, -1, -1];

pub fn assist_rarity_limit(package: Option<&Package>) -> Vec<i64> {
    let parsed = package
        .and_then(|package| package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS))
        .and_then(|root| root.list("FriendAssistRarityLimit"))
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.i64(index))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if parsed.is_empty() {
        DEFAULT_ASSIST_RARITY_LIMIT.to_vec()
    } else {
        parsed
    }
}

/// 干员职业枚举（CharacterData.Profession）。
pub const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";
/// 信赖上限缺省值（官方 `FavorTable.maxFavor`）。
pub const DEFAULT_MAX_FAVOR: i64 = 25570;

/// 原生干员、形态及保全战术装备记录的是单一职业位，不能直接查合并表中的类别序号。
pub fn profession_from_mask(package: &Package, value: i64) -> Option<&str> {
    let mask = u64::try_from(value).ok().filter(|mask| mask.is_power_of_two())?;
    package.enum_name("enum__Torappu_ProfessionID", i64::from(mask.trailing_zeros()))
}

pub fn assist_char_profession(package: &Package, char_id: &str) -> Option<String> {
    let record = package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .or_else(|| package.record(CHAR_PATCH_TABLE, "PatchChars", char_id))?;
    profession_from_mask(package, record.i64("Profession")?).map(str::to_owned)
}

/// 自定义 JSON 的基础干员用类别序号，原生记录用单一职业位。
pub fn record_profession<'a>(package: &'a Package, record: &dtnext_data::Record<'_>) -> Option<&'a str> {
    let value = record.i64("Profession")?;
    if record.pos() == 0 {
        package.enum_name(PROFESSION_ENUM, value)
    } else {
        profession_from_mask(package, value)
    }
}

pub fn char_profession(package: &Package, char_id: &str) -> Option<String> {
    if let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) {
        return record_profession(package, &record).map(str::to_owned);
    }
    let patch = package.record(CHAR_PATCH_TABLE, "PatchChars", char_id)?;
    profession_from_mask(package, patch.i64("Profession")?).map(str::to_owned)
}

/// 从内容包读信赖上限（缺表/缺字段回退 25570）。
pub fn load_max_favor(package: &Package) -> i64 {
    let Some(root) = package.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return DEFAULT_MAX_FAVOR;
    };
    root.i64("MaxFavor")
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_MAX_FAVOR)
}

/// 技能官方解锁表（skillId + 解锁所需精英阶段）。
pub fn official_skills(package: &Package, char_id: &str) -> Vec<(String, i64)> {
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
        return Vec::new();
    };
    let Some(skills) = record.list("Skills") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..skills.len() {
        let Some(skill) = skills.table(index) else {
            continue;
        };
        let Some(skill_id) = skill.str("SkillId") else {
            continue;
        };
        let phase = skill
            .table("InitialUnlockCond")
            .or_else(|| skill.table("UnlockCond"))
            .and_then(|cond| cond.i64("Phase"))
            .unwrap_or(0)
            .max(0);
        out.push((skill_id.to_string(), phase));
    }
    out
}

pub fn char_key(inst: i64) -> String {
    inst.to_string()
}

pub fn char_object(
    state: &mut PlayerState,
    char_inst_id: i64,
) -> Option<Map<String, Value>> {
    let key = char_key(char_inst_id);
    state
        .get(&["troop", "chars", key.as_str()])?
        .as_object()
        .cloned()
}

pub fn char_id_of(char: &Map<String, Value>) -> Option<String> {
    char.get("charId")
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub fn char_i64(char: &Map<String, Value>, name: &str) -> Option<i64> {
    char.get(name).and_then(Value::as_i64)
}

/// 基础职业也可能保存在 tmpl[charId]，此时写本体字段不会生效。
pub fn active_profile_ref(char: &Map<String, Value>) -> Option<(&str, Option<&str>, &Map<String, Value>)> {
    let base = char.get("charId")?.as_str()?;
    let target = char
        .get("currentTmpl")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(base);
    if let Some(profile) = char.get("tmpl").and_then(Value::as_object).and_then(|map| map.get(target)) {
        return Some((target, Some(target), profile.as_object()?));
    }
    (target == base).then_some((base, None, char))
}

pub fn active_profile(char: &Map<String, Value>) -> Option<(String, Option<String>, Map<String, Value>)> {
    let (target, template, profile) = active_profile_ref(char)?;
    Some((target.to_owned(), template.map(str::to_owned), profile.clone()))
}

/// Buildin*Map 是嵌套的 list_dict，record_list 只支持带类元数据的容器，须从根记录读取。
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

pub fn patch_default_skin(package: &Package, base: &str, template: &str) -> Option<String> {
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
    built_in_skin_entries(package, "BuildinEvolveMap", base).is_some_and(|entries| {
        (0..entries.len()).any(|index| {
            entries.table(index).is_some_and(|entry| {
                entry.i64("Key").is_some_and(|required| required <= phase)
                    && entry.str("Value") == Some(skin_id)
            })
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

/// 2.7.71 中仅阿米娅有升变条件，近卫和医疗分别要求 main_08-16 和 main_14-20 达到 PASS(2)。
pub fn template_unlocked(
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

/// 养成材料（character_table LvlUpCost 的一件，对齐 ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharCostItem {
    pub id: String,
    pub ty: String,
    pub count: i64,
}

pub fn cost_items<'a>(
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

pub fn set_char_value(
    state: &mut PlayerState,
    char_inst_id: i64,
    name: &str,
    value: Value,
) -> Result<bool, RuleError> {
    let key = char_key(char_inst_id);
    Ok(state.set_value(&["troop", "chars", key.as_str(), name], value)?)
}

pub fn set_profile_value(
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

pub fn costs_affordable(state: &mut PlayerState, costs: &[CharCostItem]) -> bool {
    crate::item::first_shortage(
        state, costs.iter().map(|item| (item.id.as_str(), item.ty == "GOLD", item.count)),
    ).is_none()
}

pub fn pay_costs(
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
