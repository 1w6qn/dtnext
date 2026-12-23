use super::*;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHAR_PATCH_TABLE, CHARS_CONTAINER, PATCH_INFOS_CONTAINER, GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_data::List;
use std::collections::BTreeMap;

pub fn sync_owned_troop(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    let Some(theme) = current_theme(state) else { return Ok(()) };
    let Some(mut chars) = state.get(&["rlv2","current","troop","chars"]).and_then(|v| v.as_object().cloned()) else { return Ok(()) };
    if !chars.values().any(|v|CharacterOrigin::of(v)==CharacterOrigin::Owned) || crate::ext::ext_get(state,&["rlv2","battle"]).is_some_and(|v| !v.is_null()) {
        return Ok(());
    }
    let Some(account) = state.get(&["troop","chars"]) else { return Ok(()) };
    let by_operator: BTreeMap<_,_> = account.object_entries().filter_map(|(_,v)| Some((v["charId"].as_str()?,v))).collect();
    let max_levels = pkg.root_record(GAME_DATA_TABLE,GAME_DATA_CLASS).and_then(|v|v.int_lists("MaxLevel"))
        .or_internal("内容包缺少干员等级上限")?;
    let mut changed = false;
    for member in chars.values_mut().filter(|v| CharacterOrigin::of(v) == CharacterOrigin::Owned) {
        let Some(id) = member["charId"].as_str() else {continue};
        let Some(source) = by_operator.get(id) else {continue};
        let Some(rarity) = pkg.record(CHARACTER_TABLE,CHARS_CONTAINER,id)
            .and_then(|row|dtnext_rules_core::character::character_rarity(&row)) else {continue};
        let mut profile = build_recruit_candidate(source,0,rarity,0,&max_levels);
        if member["upgradePhase"].as_i64().is_some_and(|n|n>0) { project_direct_upgrade(source,&mut profile); }
        project_capped_skills(pkg,&mut profile);
        super::training_effects::project_char(state,&theme,id,&mut profile);
        select_while_legal(member,&mut profile);
        // Origin, local buffs, deployment, instance id and module-owned properties survive recataloguing.
        let Some(target) = member.as_object_mut() else {continue};
        for k in ["level","evolvePhase","exp","potentialRank","mainSkillLvl","favorPoint","skin","defaultSkillIndex",
                  "skills","equip","currentEquip","tmpl","currentTmpl","master"] {
            if target.get(k) != profile.get(k) {
                if let Some(value) = profile.get(k) {target.insert(k.into(),value.clone());} else {target.remove(k);}
                changed = true;
            }
        }
    }
    if changed { state.set_value(&["rlv2","current","troop","chars"],Value::Object(chars))?; }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CharacterOrigin { Owned, Temporary, Support, Reserve, Monthly, Mercenary, Other }

impl CharacterOrigin {
    pub(super) fn of(profile: &Value) -> Self {
        match profile["type"].as_str() {
            Some("NORMAL" | "UPGRADE_BONUS" | "UPGRADE_BUFF" | "UPGRADE") => Self::Owned,
            Some("FREE" | "THIRD") => Self::Temporary,
            Some("ASSIST") => Self::Support,
            Some("THIRD_LOW") => Self::Reserve,
            Some("MONTHLY") => Self::Monthly,
            Some(super::mercenary::STATE) => Self::Mercenary,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum RecruitAction { Hire, Promote, Cure, Candle }

impl RecruitAction {
    pub(super) fn promotes(self) -> bool { matches!(self, Self::Promote) }
    pub(super) fn special(self) -> bool { matches!(self, Self::Cure | Self::Candle) }
    pub(super) fn hired(self) -> bool { matches!(self, Self::Hire) }
}

pub(super) fn select_while_legal(previous: &Value, projected: &mut Value) {
    if let Some(index) = previous["defaultSkillIndex"].as_u64().and_then(|n| usize::try_from(n).ok()) {
        if previous["skills"].get(index).and_then(|s| s["skillId"].as_str()).is_some_and(|id|
            projected["skills"].get(index).is_some_and(|s| s["skillId"] == id && (s["unlock"] == 1 || s["unlock"] == true))) {
            projected["defaultSkillIndex"] = json!(index);
        }
    }
    if let Some(equip) = previous["currentEquip"].as_str().filter(|id| projected["equip"].get(id).is_some()) {
        projected["currentEquip"] = json!(equip);
    }
    if let Some(form) = previous["currentTmpl"].as_str().filter(|id| projected["tmpl"].get(id).is_some()) {
        projected["currentTmpl"] = json!(form);
    }
    if let Some(templates) = projected.get_mut("tmpl").and_then(Value::as_object_mut) {
        for (id, profile) in templates {
            if let Some(old) = previous["tmpl"].get(id) { select_while_legal(old, profile); }
        }
    }
}

pub(super) fn deploy_from_quote(result: &Value, inst: &str, previous: Option<&Value>, action: RecruitAction) -> Value {
    let mut member = previous.cloned().unwrap_or_else(|| json!({}));
    if let (Some(to),Some(from)) = (member.as_object_mut(),result.as_object()) {
        for (key,value) in from {
            if !matches!(key.as_str(),"instId"|"population"|"troopInstId"|"isUpgrade"|"isCure") {
                to.insert(key.clone(),value.clone());
            }
        }
        for key in ["population","troopInstId","isUpgrade","isCure"] { to.remove(key); }
    }
    member["instId"] = json!(inst);
    if let Some(prior) = previous {
        if let Some(origin) = prior["type"].as_str() { member["type"] = json!(origin); }
        if action.promotes() { select_while_legal(prior, &mut member); }
    }
    member
}

pub(in crate::rlv2) fn project_capped_skills(pkg: &Package, candidate: &mut Value) {
    let phase = some_or!(candidate["evolvePhase"].as_i64().filter(|phase| *phase < 2), return);
    let char_id = some_or!(candidate["charId"].as_str().map(str::to_owned), return);
    let level = candidate["level"].as_i64().unwrap_or(1);
    let base = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id);
    if let Some(available) = base.as_ref().and_then(|row| row.list("Skills")) {
        cap_skill_profile(&available, (phase, level), candidate);
    }
    // 升变标识也会用于查找召唤物，只有内容包登记了升变的干员才能使用它。
    if candidate["currentTmpl"] == char_id
        && base.is_some()
        && pkg.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id).is_none()
        && candidate["tmpl"].as_object().is_some_and(|profiles| {
            profiles.len() == 1 && profiles.contains_key(&char_id)
        })
    {
        if let Some(candidate) = candidate.as_object_mut() {
            candidate.remove("currentTmpl");
            candidate.remove("tmpl");
        }
    }
    if let Some(templates) = candidate.get_mut("tmpl").and_then(Value::as_object_mut) {
        for (id, profile) in templates {
            let definition = if *id == char_id {
                base.clone()
            } else {
                pkg.record(CHAR_PATCH_TABLE, "PatchChars", id)
            };
            if let Some(available) = definition.and_then(|row| row.list("Skills")) {
                cap_skill_profile(&available, (phase, level), profile);
            }
        }
    }
}

fn cap_skill_profile(
    available: &List<'_>,
    effective_level: (i64, i64),
    profile: &mut Value,
) {
    let preferred = profile["defaultSkillIndex"]
        .as_i64()
        .and_then(|index| usize::try_from(index).ok());
    let skills = some_or!(profile.get_mut("skills").and_then(Value::as_array_mut), return);
    for (index, skill) in skills.iter_mut().enumerate() {
        let skill = some_or!(skill.as_object_mut(), continue);
        let skill_id = skill.field_str("skillId");
        let matches = |row: &Record<'_>| row.str("SkillId") == skill_id;
        let row = available.table(index).filter(matches).or_else(|| {
            available.records().find(matches)
        });
        if let Some(row) = row {
            let condition = row.table("InitialUnlockCond").or_else(|| row.table("UnlockCond"));
            let required = (
                condition.as_ref().and_then(|row| row.i64("Phase")).unwrap_or(0),
                condition.as_ref().and_then(|row| row.i64("Level")).unwrap_or(0),
            );
            skill.insert("unlock".into(), json!(i64::from(effective_level >= required)));
        }
        skill.insert("specializeLevel".into(), json!(0));
    }
    let unlocked = |skill: &Value| skill["unlock"] == 1 || skill["unlock"] == true;
    let selected = preferred
        .filter(|&index| skills.get(index).is_some_and(unlocked))
        .or_else(|| skills.iter().position(unlocked))
        .map_or(-1, |index| index as i64);
    profile["defaultSkillIndex"] = json!(selected);
}

pub(in crate::rlv2) fn project_direct_upgrade(source: &Value, candidate: &mut Value) {
    for field in ["evolvePhase", "level", "exp"] {
        if let Some(value) = source.get(field) {
            candidate[field] = value.clone();
        }
    }
    if let Some(operator) = candidate.as_object_mut() {
        for field in ["skills", "defaultSkillIndex", "currentEquip", "equip", "currentTmpl", "tmpl"] {
            if let Some(value) = source.get(field) {
                operator.insert(field.into(), value.clone());
            } else if matches!(field, "currentTmpl" | "tmpl") {
                operator.remove(field);
            }
        }
    }
    candidate["upgradeLimited"] = json!(false);
    candidate["upgradePhase"] = json!(1);
}

/// 主账号干员 → 招募候选。技能在直升和其它招募效果确定最终精英阶段后投影。
pub(in crate::rlv2) fn build_recruit_candidate(
    source: &Value,
    index: usize,
    rarity_idx: i64,
    population: i64,
    max_levels: &[Vec<i64>],
) -> Value {
    let source_evolve = source.field_i64("evolvePhase")
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.field_i64("level").unwrap_or(1);
    let mut exp = source.field_i64("exp").unwrap_or(0);
    // 官服 res1049 的候选 26 显示，首次招募精二干员时降为精一满级。
    if source_evolve == 2 {
        evolve_phase = 1;
        exp = 0;
        if rarity_idx >= 0 {
            level = max_levels
                .get(rarity_idx as usize)
                .and_then(|row| row.get(1))
                .copied()
                .unwrap_or(1);
        }
    }
    let mut obj = Map::new();
    obj.insert("instId".into(), json!(index.to_string()));
    obj.insert(
        "charId".into(),
        json!(source.get("charId").and_then(Value::as_str).unwrap_or("")),
    );
    obj.insert("type".into(), json!("NORMAL"));
    obj.insert(
        "favorPoint".into(),
        json!(source.get("favorPoint").map(super::recruit::value_round_i64).unwrap_or(0)),
    );
    obj.insert(
        "potentialRank".into(),
        json!(source
            .get("potentialRank")
            .and_then(Value::as_i64)
            .unwrap_or(0)),
    );
    obj.insert(
        "mainSkillLvl".into(),
        json!(source
            .get("mainSkillLvl")
            .and_then(Value::as_i64)
            .unwrap_or(1)),
    );
    obj.insert(
        "skin".into(),
        json!(source.get("skin").and_then(Value::as_str).unwrap_or("")),
    );
    obj.insert("level".into(), json!(level));
    obj.insert("exp".into(), json!(exp));
    obj.insert("evolvePhase".into(), json!(evolve_phase));
    obj.insert(
        "defaultSkillIndex".into(),
        json!(source
            .get("defaultSkillIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)),
    );
    obj.insert(
        "skills".into(),
        source.get("skills").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert("upgradeLimited".into(), json!(max_levels.get(rarity_idx as usize).is_some_and(|phases| phases.len() > 2)));
    obj.insert("upgradePhase".into(), json!(0));
    obj.insert("isUpgrade".into(), json!(false));
    obj.insert("isCure".into(), json!(false));
    obj.insert("population".into(), json!(population.max(0)));
    obj.insert(
        "charBuff".into(),
        source.get("charBuff").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert("troopInstId".into(), json!("0"));
    for key in ["master", "equip", "currentEquip", "currentTmpl", "tmpl"] {
        if let Some(value) = source.get(key) {
            if !value.is_null() {
                obj.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(obj)
}
