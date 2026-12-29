use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::template_available;

pub(super) fn lobby_profile(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    detail: Record<'_>,
    squads: Value,
    characters: Value,
) -> RuleResult<Value> {
    let identities = detail.list("IdentityDataList").or_internal("促融共竞缺少干员身份配置")?;
    // 测试版和两期正式赛季的 TEMPORARY 身份都使用 group_3。
    let temporary = identities.find_by_str("Id", "group_3").or_internal("促融共竞缺少临时干员身份")?;
    let mut profile = crate::social_profile(state, uid);
    profile["squads"] = squads;
    profile["characters"] = characters;
    profile["tempCharMax"] = json!(temporary.i64("MaxNum").or_internal("促融共竞缺少临时干员上限")?);
    profile["tempChars"] = temporary_operators(package, detail)?;
    profile["nameCard"] = state.get(&["nameCardStyle"]).unwrap_or(json!({}));
    Ok(profile)
}

fn temporary_operators(package: &Package, detail: Record<'_>) -> RuleResult<Value> {
    let list = detail.list("TempCharDataList").or_internal("促融共竞缺少临时干员表")?;
    let mut operators = Map::new();
    for (index, config) in list.records().enumerate() {
        let id = config.require_str("CharId")?;
        let stat = |field| config.i64(field).or_internal("促融共竞缺少临时干员属性");
        let character = package.character(id).or_internal("促融共竞临时干员不在当前原包")?;
        let count = character.list("Skills").map_or(0, |skills| skills.len());
        let skill = json!({"unlock":1, "specializeLevel":stat("SpecializeLevel")?});
        let instance = 1_000_000 + index;
        let skin = config.nonempty_str("SkinId").map_or_else(|| format!("{id}#1"), str::to_owned);
        operators.insert(instance.to_string(), json!({
            "instId": instance, "charId": id, "level": stat("Level")?,
            "evolvePhase": stat("EvolvePhase")?,
            "mainSkillLvl": stat("MainSkillLevel")?,
            "potentialRank": stat("PotentialRank")?,
            "favorPoint": stat("FavorPoint")?,
            "defaultSkillIndex": if count == 0 { -1 } else { 0 },
            "skills": vec![skill; count], "skin": skin,
        }));
    }
    Ok(Value::Object(operators))
}

pub(super) fn slots(squad: &Value) -> impl Iterator<Item = &Value> {
    ["prefer", "backup"]
        .into_iter()
        .flat_map(|group| squad[group].array_items())
}

pub(super) fn selected_count(squad: &Value, characters: &Value) -> Option<usize> {
    let mut slots = slots(squad).peekable();
    slots.peek()?;
    let roster: BTreeSet<_> = slots
        .filter_map(|slot| slot["charInstId"].as_i64())
        .filter_map(|instance| characters[instance.to_string()]["charId"].as_str())
        .collect();
    Some(roster.len())
}

pub(super) struct SelectedSlot {
    pub instance: i64,
    pub char_id: String,
    pub value: Value,
}

pub(super) fn select(
    state: &mut PlayerState,
    package: &Package,
    slot: &Value,
) -> RuleResult<SelectedSlot> {
    let instance = slot["charInstId"]
        .as_i64().filter(|&id| id > 0).or_bad_request("无效的促融共竞编队干员")?;
    let character = state
        .get(&["troop", "chars", &instance.to_string()]).or_bad_request("促融共竞编队包含未拥有的干员")?;
    let char_id = character["charId"].as_str().or_internal("促融共竞编队干员缺少编号")?;
    let template = slot["currentTmpl"].str_or_empty();
    let form = if template.is_empty() {
        character["tmpl"].get(char_id).filter(|form| form.is_object()).unwrap_or(&character)
    } else {
        &character["tmpl"][template]
    };
    let locked = || RuleError::bad_request("编队所选的干员形态、技能或模组未解锁");
    let choice = if template.is_empty() { slot } else { slot["tmpl"].get(template).unwrap_or(slot) };
    let value = json!({
        "charInstId": instance, "currentTmpl": template,
        "skillIndex": choice.field_i64("skillIndex").or_else(|| form.field_i64("defaultSkillIndex")).unwrap_or(-1),
        "currentEquip": choice.get("currentEquip").unwrap_or(&form["currentEquip"]).str_or_empty(),
    });
    if (!template.is_empty() && (!form.is_object() || !template_available(state, package, char_id, template)))
        || !valid_slot_choice(&value, form)
    {
        return Err(locked());
    }
    if !slot["tmpl"].is_null() {
        let patches = slot["tmpl"].as_object().or_bad_request("无效的干员形态配置")?;
        for (id, choice) in patches {
            let owned = &character["tmpl"][id];
            if !choice.is_object()
                || !owned.is_object()
                || id != template && (!template_available(state, package, char_id, id)
                    || !valid_slot_choice(choice, owned))
            {
                return Err(locked());
            }
        }
    }
    Ok(SelectedSlot {
        instance,
        char_id: char_id.to_owned(),
        value,
    })
}

fn valid_slot_choice(choice: &Value, owned: &Value) -> bool {
    let valid_skill = choice.field_i64("skillIndex").is_none_or(|index| {
        let skills = owned["skills"].as_array().map_or(&[][..], Vec::as_slice);
        dtnext_rules_core::squad::selected_skill(skills, index).is_some()
    });
    let valid_equip = choice.field_str("currentEquip")
        .is_none_or(|id| {
            id.is_empty() || dtnext_rules_core::equipment::selectable(&owned["equip"][id])
        });
    valid_skill && valid_equip
}
