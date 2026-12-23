use super::*;
use crate::rlv2::{common, mercenary, recruit, rogue_4_mechanics, starting_character};
use dtnext_rules_core::character::{
    self, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use std::collections::BTreeSet;

fn recruitable<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    let row = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
    (id.starts_with("char_") && row.bool("IsNotObtainable") != Some(true)).then_some(row)
}

pub(super) fn catalog(state: &mut PlayerState, pkg: &Package, _theme: &str) -> Value {
    let roster = state.get(&["troop", "chars"]).unwrap_or_default();
    let owned: BTreeSet<_> = roster.object_values().filter_map(|op| op["charId"].as_str()).collect();
    let mut rows = Map::new();
    for id in pkg.keys(CHARACTER_TABLE, CHARS_CONTAINER).unwrap_or_default() {
        let Some(row) = recruitable(pkg, &id) else { continue };
        let Some(phases) = row.list("Phases") else { continue };
        rows.insert(id.clone(), json!({
            "name": row.nonempty_str("Name").unwrap_or(&id),
            "owned": owned.contains(id.as_str()),
            "phase": phases.len().saturating_sub(1),
        }));
    }
    if let Some(chars) = state.get(&["rlv2", "current", "troop", "chars"]) {
        for op in chars.object_values() {
            let Some(id) = op["charId"].as_str() else { continue };
            let Some((_, _, profile)) = op.as_object().and_then(character::active_profile_ref) else { continue };
            let Some(row) = rows.get_mut(id) else { continue };
            if let Some(definition) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id) {
                row["skillCap"] = json!(skill_cap(&definition, op["evolvePhase"].i64_or_zero(), op["level"].i64_or_zero()));
            }
            for skill in profile.field_array("skills").into_iter().flatten() {
                let Some(key) = skill["skillId"].as_str() else { continue };
                if let Some(name) = pkg.record("skill_table", "Skills", key)
                    .and_then(|s| s.list("Levels")?.table(0)?.nonempty_str("Name"))
                {
                    row["skills"][key] = json!(name);
                }
            }
        }
    }
    Value::Object(rows)
}

fn add(state: &mut PlayerState, pkg: &Package, current: &Value, action: &Value) -> RuleResult {
    let id = action["charId"].as_str().or_bad_request("请选择干员")?;
    let row = recruitable(pkg, id).or_bad_request("找不到可招募的干员")?;
    RuleError::reject_if(mercenary::in_troop(current, id, false), "该干员已在本局队伍中")?;
    let chars = current["troop"]["chars"].as_object().or_bad_request("本局尚无队伍")?;
    let inst = recruit::next_troop_inst(state, chars)?;
    let mut op = match action["source"].as_str() {
        Some("owned") => {
            let source = recruit::owned_operator(state, action).or_bad_request("账号未持有该干员")?;
            let rarity = character::character_rarity(&row).or_bad_request("缺少干员稀有度")?;
            let levels = pkg.root_record(character::GAME_DATA_TABLE, character::GAME_DATA_CLASS)
                .and_then(|row| row.int_lists("MaxLevel")).or_bad_request("缺少干员等级表")?;
            let mut op = recruit::build_recruit_candidate(&source, 0, rarity, 0, &levels);
            if source["evolvePhase"] == 2 {
                recruit::project_direct_upgrade(&source, &mut op);
            }
            let fields = op.as_object_mut().or_bad_request("账号干员资料无效")?;
            for key in ["population", "isUpgrade", "isCure", "troopInstId"] {
                fields.remove(key);
            }
            op["instId"] = json!(inst);
            op
        }
        Some("preset") => starting_character::build(
            pkg, current["game"]["theme"].str_or_empty(),
            starting_character::Member { id, template: None }, inst, "FREE", false,
        ).map_err(|error| RuleError::bad_request(error.message()))?,
        _ => return Err(RuleError::bad_request("请选择账号或预设练度")),
    };
    recruit::project_capped_skills(pkg, &mut op);
    state.set_value(&["rlv2", "current", "troop", "chars", &inst.to_string()], op)?;
    Ok(())
}

fn remove(state: &mut PlayerState, pkg: &Package, now: i64, current: &Value, inst: &str) -> RuleResult {
    let number = inst.parse::<i64>().map_err(|_| RuleError::bad_request("本局干员编号无效"))?;
    if current["game"]["theme"] == "rogue_4" {
        let carry = &current["module"]["fragment"]["troopCarry"];
        if carry.array_items().any(|id| id == inst) {
            let kept = carry.array_items().filter_map(Value::as_str)
                .filter(|&id| id != inst).map(str::to_owned).collect::<Vec<_>>();
            rogue_4_mechanics::set_troop_carry(state, pkg, now, &kept)?;
        }
        state.remove_value_with_delta(&["rlv2", "current", "module", "fragment", "troopWeights", inst])?;
    }
    state.remove_value_with_delta(&["rlv2", "current", "troop", "chars", inst])?;
    crate::ext::ext_remove(state, &["rlv2", "run", "assistUpgrade", inst])?;
    let retired = crate::ext::ext_get_i64(state, recruit::RETIRED_TROOP_INST).unwrap_or(0);
    crate::ext::ext_set_i64(state, recruit::RETIRED_TROOP_INST, number.max(retired))?;
    Ok(())
}

fn skill_cap(row: &Record<'_>, phase: i64, level: i64) -> i64 {
    1 + row.records("AllSkillLvlup").take_while(|entry| {
        entry.table("UnlockCond").is_none_or(|cond| {
            (phase, level) >= (cond.i64_or_zero("Phase"), cond.i64_or_zero("Level"))
        })
    }).count() as i64
}

fn phase(pkg: &Package, row: &Record<'_>, op: &mut Value, target: i64) -> RuleResult {
    let level = row.list("Phases").and_then(|phases| phases.table(usize::try_from(target).ok()?))
        .and_then(|data| data.i64("MaxLevel")).filter(|&level| level > 0)
        .or_bad_request("干员不支持该精英阶段")?;
    op["evolvePhase"] = json!(target);
    op["level"] = json!(level);
    op["exp"] = json!(0);
    op["upgradePhase"] = json!(i64::from(target == 2));
    op["upgradeLimited"] = json!(target < 2 && row.list("Phases").is_some_and(|list| list.len() > 2));
    op["mainSkillLvl"] = json!(op["mainSkillLvl"].i64_or_zero().clamp(1, skill_cap(row, target, level)));
    if target < 2 {
        recruit::project_capped_skills(pkg, op);
    } else {
        // 低精英阶段会锁住技能，恢复到精二满级时同步解锁所有职业形态。
        let unlock = |profile: &mut Value| {
            for skill in profile.get_mut("skills").and_then(Value::as_array_mut).into_iter().flatten() {
                skill["unlock"] = json!(1);
            }
            if profile["defaultSkillIndex"] == -1 && !profile["skills"][0].is_null() {
                profile["defaultSkillIndex"] = json!(0);
            }
        };
        unlock(op);
        if let Some(profiles) = op.get_mut("tmpl").and_then(Value::as_object_mut) {
            for profile in profiles.values_mut() {
                unlock(profile);
            }
        }
    }
    Ok(())
}

fn skill(pkg: &Package, row: &Record<'_>, op: &mut Value, action: &Value, target: i64) -> RuleResult {
    let phase = op["evolvePhase"].i64_or_zero();
    let cap = skill_cap(row, phase, op["level"].i64_or_zero());
    if action["op"] == "level" {
        RuleError::reject_if(!(1..=cap).contains(&target), &format!("当前技能等级须为 1 到 {cap}"))?;
        if target < cap {
            let profiles = std::iter::once(&*op).chain(op["tmpl"].object_values());
            RuleError::reject_if(profiles.flat_map(|p| p["skills"].array_items())
                .any(|s| s["specializeLevel"].i64_or_zero() > 0), "请先清除干员各形态的专精")?;
        }
        op["mainSkillLvl"] = json!(target);
        return Ok(());
    }
    let index = action["index"].as_u64().or_bad_request("请选择技能")? as usize;
    let (form, template, profile) = op.as_object().and_then(character::active_profile_ref)
        .or_bad_request("干员当前形态无效")?;
    let selected = profile.field_array("skills").and_then(|rows| rows.get(index))
        .filter(|s| s["unlock"] == 1 || s["unlock"] == true).or_bad_request("技能尚未解锁")?;
    let mastery = action["op"] == "mastery";
    if mastery {
        let definition = if op["charId"] == form { *row } else {
            pkg.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, form).or_bad_request("缺少升变资料")?
        };
        let max = definition.records("Skills").find(|s| s.str("SkillId") == selected["skillId"].as_str())
            .and_then(|s| s.list("SpecializeLevelUpData")).map_or(0, |list| list.len() as i64);
        RuleError::reject_if(!(0..=max).contains(&target), "该技能不支持此专精等级")?;
        RuleError::reject_if(target > 0 && (phase < 2 || op["mainSkillLvl"] != cap), "专精需要精二及满级技能")?;
    }
    let template = template.map(str::to_owned);
    let profile = match template {
        Some(key) => &mut op["tmpl"][key],
        None => op,
    };
    if mastery {
        profile["skills"][index]["specializeLevel"] = json!(target);
    } else {
        profile["defaultSkillIndex"] = json!(index);
    }
    Ok(())
}

pub(super) fn apply(state: &mut PlayerState, pkg: &Package, now: i64, action: &Value) -> RuleResult {
    let current = common::require_current(state)?;
    let troop = &current["troop"];
    RuleError::reject_if(current["inventory"]["recruit"].object_values().any(|t| t["state"] == 1),
        "请先完成正在进行的招募，再修改队伍")?;
    let operation = action["op"].str_or_empty();
    if operation == "add" {
        add(state, pkg, &current, action)?;
    } else {
        let inst = action["inst"].as_str().or_bad_request("请选择本局干员")?;
        let mut op = troop["chars"].get(inst).cloned().or_bad_request("该干员已离队")?;
        RuleError::reject_if(troop["expedition"].array_items().any(|id| id == inst)
            || troop["expeditionDetails"].get(inst).is_some()
            || ["char", "charList"].iter().any(|&field| troop["expeditionReturn"][field]
                .array_items().any(|entry| entry["instId"] == inst)), "请先确认该干员派遣归来")?;
        if operation == "remove" {
            remove(state, pkg, now, &current, inst)?;
        } else {
            let row = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, op["charId"].str_or_empty())
                .or_bad_request("缺少该干员的内容包资料")?;
            let target = action["value"].as_i64().or_bad_request("缺少目标数值")?;
            match operation {
                "phase" => phase(pkg, &row, &mut op, target)?,
                "skill" | "level" | "mastery" => skill(pkg, &row, &mut op, action, target)?,
                _ => return Err(RuleError::bad_request("未知的本局干员操作")),
            }
            state.set_value(&["rlv2", "current", "troop", "chars", inst], op)?;
        }
    }
    if current["game"]["theme"] == "rogue_4" && matches!(operation, "add" | "remove" | "phase") {
        rogue_4_mechanics::refresh_troop(state, pkg)?;
    }
    Ok(())
}
