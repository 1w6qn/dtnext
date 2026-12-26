use super::*;
use crate::rlv2::{common, mercenary, recruit, rogue_4_mechanics, starting_character};
use dtnext_rules_core::character::{
    self, ProfileRef, ProfileRow, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use std::collections::BTreeSet;

fn recruitable(id: &str, row: &Record<'_>) -> bool {
    id.starts_with("char_") && row.bool("IsNotObtainable") == Some(false)
}

pub(super) fn catalog(state: &mut PlayerState, pkg: &Package, _theme: &str) -> Value {
    let owned: BTreeSet<_> = state.object_rows(&["troop", "chars"]).into_iter().flatten()
        .filter_map(|(_, op)| op.get_str("charId")).collect();
    let mut rows = Map::new();
    for (id, row) in pkg.records(CHARACTER_TABLE, CHARS_CONTAINER) {
        if !recruitable(id, &row) { continue }
        let Some(phases) = row.list("Phases") else { continue };
        rows.insert(id.to_owned(), json!({
            "name": row.nonempty_str("Name").unwrap_or(id),
            "owned": owned.contains(id),
            "phase": phases.len().saturating_sub(1),
        }));
    }
    if let Some(chars) = state.object_rows(&["rlv2", "current", "troop", "chars"]) {
        for (_, op) in chars {
            let Some(profile) = ProfileRow::active(op) else { continue };
            let id = profile.base_id.as_ref();
            let Some(row) = rows.get_mut(id) else { continue };
            if let Some(definition) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id) {
                row["skillCap"] = json!(skill_cap(&definition,
                    op.get_i64("evolvePhase").unwrap_or(0), op.get_i64("level").unwrap_or(0)));
            }
            for skill in profile.skills().into_iter().flatten() {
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
    let row = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
        .filter(|row| recruitable(id, row)).or_bad_request("找不到可招募的干员")?;
    RuleError::reject_if(mercenary::in_troop(current, id, false), "该干员已在本局队伍中")?;
    let chars = current["troop"]["chars"].as_object().or_bad_request("本局尚无队伍")?;
    let inst = recruit::next_troop_inst(state, chars)?;
    let mut op = match action["source"].as_str() {
        Some("owned") => {
            let source = recruit::owned_operator(state, action).or_bad_request("账号未持有该干员")?;
            let rarity = character::character_rarity(&row).or_bad_request("缺少干员稀有度")?;
            let levels = pkg.root(character::GAME_DATA_TABLE)
                .and_then(|row| row.int_lists("MaxLevel")).or_bad_request("缺少干员等级表")?;
            let mut op = recruit::build_recruit_candidate(&source, 0, rarity, 0, &levels).or_internal("干员精一等级上限缺失")?;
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

fn skill_cap(row: &Record<'_>, phase: i64, level: i64) -> Option<i64> {
    let mut cap = 1;
    for entry in row.records("AllSkillLvlup") {
        if let Some(cond) = entry.table("UnlockCond") {
            if (phase, level) < (cond.enum_value("Phase")?, cond.i64("Level")?) {
                break;
            }
        }
        cap += 1;
    }
    Some(cap)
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
    op["mainSkillLvl"] = json!(op["mainSkillLvl"].i64_or_zero().clamp(1, skill_cap(row, target, level).or_internal("技能解锁条件无效")?));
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
    let cap = skill_cap(row, phase, op["level"].i64_or_zero()).or_internal("技能解锁条件无效")?;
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
    let profile = op.as_object().and_then(ProfileRef::active)
        .or_bad_request("干员当前形态无效")?;
    let selected = profile.skills().and_then(|rows| rows.get(index))
        .filter(|s| s["unlock"] == 1 || s["unlock"] == true).or_bad_request("技能尚未解锁")?;
    let mastery = action["op"] == "mastery";
    if mastery {
        let definition = if profile.base_id == profile.id() { *row } else {
            pkg.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, profile.id()).or_bad_request("缺少升变资料")?
        };
        let max = definition.records("Skills").find(|s| s.str("SkillId") == selected["skillId"].as_str())
            .and_then(|s| s.list("SpecializeLevelUpData")).map_or(0, |list| list.len() as i64);
        RuleError::reject_if(!(0..=max).contains(&target), "该技能不支持此专精等级")?;
        RuleError::reject_if(target > 0 && (phase < 2 || op["mainSkillLvl"] != cap), "专精需要精二及满级技能")?;
    }
    let slot = profile.slot.to_owned_slot();
    let profile = op.as_object_mut().and_then(|op| slot.data_mut(op)).or_bad_request("干员当前形态无效")?;
    if mastery {
        profile["skills"][index]["specializeLevel"] = json!(target);
    } else {
        profile.insert("defaultSkillIndex".into(), json!(index));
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
