pub(crate) mod assist;

use dtnext_rules_core::some_or;
use dtnext_data::enums::PROFESSION_ID;
use dtnext_rules_core::character::{record_profession, skill_unlock_requirement};
use super::*;

/// 多职业券优先保留当前形态；单职业券选择与券一致的已解锁形态。
pub(super) fn amiya_ticket_form<'a>(
    source: &Value,
    base_matches: bool,
    forms: &'a [crate::recruit_effects::HopeProfession<'a>],
    professions: &[&str],
) -> Option<&'a str> {
    let current = source["currentTmpl"].as_str().unwrap_or(AMIYA);
    let mut allowed = forms.iter()
        .filter(|form| form.profession.is_some_and(|role| professions.contains(&role)))
        .map(|form| form.template_id);
    allowed.clone().find(|&id| id == current)
        .or_else(|| base_matches.then_some(AMIYA))
        .or_else(|| allowed.next())
}

pub(super) fn project_amiya_ticket_form(pkg: &Package, source: &Value, form: &str) -> Option<Value> {
    let mut source = source.as_object()?.clone();
    let mut templates = source.field_object("tmpl").cloned().unwrap_or_default();
    for id in [AMIYA, form] {
        if !templates.get(id).is_some_and(Value::is_object) {
            let template = dtnext_rules_core::character::initial_template_profile(pkg, &source, AMIYA, id)?;
            templates.insert(id.to_owned(), Value::Object(template));
        }
    }
    source.insert("tmpl".into(), Value::Object(templates));
    source.insert("currentTmpl".into(), json!(form));
    Some(Value::Object(source))
}

pub(super) fn ticket_professions<'a>(pkg: &'a Package, info: &Record<'_>) -> Vec<&'a str> {
    let list = some_or!(info.list("ProfessionList"), return Vec::new());
    (0..list.len())
        .filter_map(|index| pkg.enum_name(PROFESSION_ID, list.i64(index)?))
        .collect()
}

pub(super) fn ticket_allows_rarity(info: &Record<'_>, rarity: i64) -> bool {
    info.list("RarityList")
        .is_some_and(|rarities| list_contains_i64(&rarities, rarity))
}

pub(crate) fn project_capped_skills(pkg: &Package, candidate: &mut Value) {
    let phase = some_or!(candidate["evolvePhase"].as_i64().filter(|phase| *phase < 2), return);
    let char_id = some_or!(candidate["charId"].as_str().map(str::to_owned), return);
    let level = candidate["level"].as_i64().unwrap_or(1);
    let base = pkg.character(&char_id);
    if let Some(available) = base.as_ref().and_then(|row| row.list("Skills")) {
        cap_skill_profile(pkg, &available, (phase, level), candidate);
    }
    // 升变标识也会用于查找召唤物，只有内容包登记了升变的干员才能使用它。
    if candidate["currentTmpl"] == char_id
        && base.is_some()
        && pkg.patch_info(&char_id).is_none()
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
                base
            } else {
                pkg.character_patch(id)
            };
            if let Some(available) = definition.and_then(|row| row.list("Skills")) {
                cap_skill_profile(pkg, &available, (phase, level), profile);
            }
        }
    }
}

fn cap_skill_profile(
    pkg: &Package,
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
            let unlocked = skill_unlock_requirement(&row).is_some_and(|required| effective_level >= required);
            skill.insert("unlock".into(), json!(i64::from(unlocked)));
        }
        skill.insert("specializeLevel".into(), json!(0));
    }
    let unlocked = dtnext_rules_core::character::skill_unlocked;
    let selected = preferred
        .filter(|&index| skills.get(index).is_some_and(unlocked))
        .or_else(|| skills.iter().position(unlocked))
        .map_or(-1, |index| index as i64);
    profile["defaultSkillIndex"] = json!(selected);
    if let Some(id) = profile["currentEquip"].as_str().filter(|id| !id.is_empty()) {
        let unlocked = dtnext_rules_core::equipment::lookup(pkg, id)
            .is_some_and(|(equip, _)| equip.available_at(effective_level.0, effective_level.1));
        if !unlocked {
            profile["currentEquip"] = Value::Null;
        }
    }
}

pub fn repair_recruit_skills(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    crate::training_effects::repair_emergency_machinist(state, pkg, current);
    if let Some(chars) = current.pointer_mut("/troop/chars").and_then(Value::as_object_mut) {
        for operator in chars.values_mut() {
            project_capped_skills(pkg, operator);
        }
    }
    let tickets = some_or!(current.pointer_mut("/inventory/recruit").and_then(Value::as_object_mut), return);
    for ticket in tickets.values_mut() {
        if let Some(candidates) = ticket.get_mut("list").and_then(Value::as_array_mut) {
            for candidate in candidates {
                project_capped_skills(pkg, candidate);
            }
        }
        if let Some(result) = ticket.get_mut("result") {
            project_capped_skills(pkg, result);
        }
        for key in ["assistList", "starFriendAssistList"] {
            if let Some(lists) = ticket.get_mut(key).and_then(Value::as_object_mut) {
                for entries in lists.values_mut().filter_map(Value::as_array_mut) {
                    for entry in entries {
                        if let Some(candidate) = entry.get_mut("recruit") {
                            project_capped_skills(pkg, candidate);
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn band_recruit_effect(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
) -> crate::rogue_6_bands::RecruitEffects {
    let used =
        crate::ext::ext_get_i64(state, crate::rogue_6_bands::DIRECT_RECRUITS_USED).unwrap_or(0);
    crate::rogue_6_bands::recruit_effect(pkg, current, used)
}

pub(crate) fn owned_operator(state: &mut PlayerState, result: &Value) -> Option<Value> {
    let id = result["charId"].as_str()?;
    state
        .get(&["troop", "chars"])?
        .as_object()?
        .values()
        .find(|ch| ch["charId"].as_str() == Some(id))
        .cloned()
}

pub(crate) fn upgrade_source(state: &mut PlayerState, pkg: &Package, operator: &Value) -> Option<Value> {
    let char_id = operator["charId"].as_str()?;
    match operator["type"].as_str() {
        Some("ASSIST") => {
            let inst = value_to_string(&operator["instId"]);
            crate::ext::ext_get(state, &["rlv2", "run", "assistUpgrade", &inst])
                .filter(|source| source["charId"] == char_id)
        }
        Some("FREE" | "THIRD") => {
            let rarity = dtnext_rules_core::character::char_rarity(pkg, char_id)?;
            let theme = current_theme(state)?;
            temporary_recruit_candidate(pkg, &theme, char_id, 0, rarity, true, &[])
        }
        Some("THIRD_LOW") => None,
        _ => owned_operator(state, operator),
    }
}

pub(super) fn difficulty_hope_delta(pkg: &Package, current: &Value, rarity: i64, initial: bool) -> i64 {
    let Some(name) = pkg.enum_name(dtnext_rules_core::tables::RARITY_ENUM, rarity) else {return 0;};
    crate::difficulty_effects::current(pkg,current).recruit_cost(name,current["player"]["cursor"]["zone"].i64_or_zero(),initial)
}

fn recruit_zone_id(current: &Value) -> Option<String> {
    let zone = current.pointer("/player/cursor/zone")?;
    if let Some(zone) = zone.as_str() {
        if zone.starts_with("zone_") || zone.starts_with("portal_zone_") {
            return Some(zone.to_owned());
        }
        return zone.parse::<i64>().ok().map(|zone| format!("zone_{zone}"));
    }
    zone.as_i64().map(|zone| format!("zone_{zone}"))
}

pub(super) fn candidate_effects(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    char_id: &str,
    alternative_professions: &[crate::recruit_effects::HopeProfession<'_>],
    best_profession_only: bool,
    upgrading: bool,
    ticket_index: &str,
    candidate_key: &str,
) -> crate::recruit_effects::CandidateEffects {
    let theme = current["game"]["theme"].as_str()
        .unwrap_or_default();
    if theme == "rogue_6" {
        return crate::recruit_effects::CandidateEffects::default();
    }
    let excluded_once_slots = unavailable_once_relics(state, ticket_index);
    let limited_direct_used =
        crate::ext::ext_get_i64(state, crate::rogue_6_bands::DIRECT_RECRUITS_USED)
            .unwrap_or(0)
            .saturating_add(reserved_limited_direct_tickets(state, ticket_index));
    crate::recruit_effects::candidate_effects(
        pkg,
        current,
        char_id,
        alternative_professions,
        best_profession_only,
        upgrading,
        recruit_zone_id(current).as_deref(),
        crate::random::keyed(state, current, "recruit-effect", &format!("{ticket_index}|{candidate_key}")),
        limited_direct_used,
        &excluded_once_slots,
    )
}

pub(crate) fn project_direct_upgrade(source: &Value, candidate: &mut Value) {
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

/// PRTS《集成战略》r448680，萨卡兹起采用新的招募与进阶希望表。
pub(super) fn base_hope(theme: &str, rarity: i64, upgrade: bool) -> i64 {
    let modern = matches!(theme, "rogue_4" | "rogue_5" | "rogue_6");
    let costs = match (modern, upgrade) {
        (false, false) => [0, 0, 0, 2, 3, 6],
        (false, true) => [0, 0, 0, 1, 2, 3],
        (true, false) => [0, 0, 0, 0, 2, 6],
        (true, true) => [0, 0, 0, 1, 1, 3],
    };
    costs.get(rarity as usize).copied().unwrap_or(0)
}

pub(super) fn recruit_ticket_info<'a>(detail: &Record<'a>, ticket_id: &str) -> Option<Record<'a>> {
    ticket_definition(detail, ticket_id).map(|(info, _)| info)
}

pub(super) fn ticket_definition<'a>(detail: &Record<'a>, ticket_id: &str) -> Option<(Record<'a>, bool)> {
    for field in ["RecruitTickets", "UpgradeTickets"] {
        if let Some(entry) = detail.list(field).and_then(|list| list.find_by_str("Key", ticket_id)) {
            return Some((entry.table("Value")?, field == "UpgradeTickets"));
        }
    }
    None
}

pub(super) fn list_contains_i64(list: &List<'_>, value: i64) -> bool {
    (0..list.len()).any(|index| list.i64(index) == Some(value))
}

pub(super) fn mark_candle_ticket(result: &mut Value, pkg: &Package, theme: &str, ticket: &str) -> bool {
    let buff = some_or!(crate::training::candle_buff_for_ticket(pkg, theme, ticket), return false);
    let mut buffs = result["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|value| value.as_str() == Some(buff)) {
        buffs.push(json!(buff));
        result["charBuff"] = json!(buffs);
    }
    true
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

/// 技能在直升和其它招募效果确定最终精英阶段后投影。
fn candidate_profile(
    source: &Value,
    index: usize,
    rarity: i64,
    max_levels: &[Vec<i64>],
) -> Option<(Value, bool)> {
    let phase = source["evolvePhase"].i64_or_zero();
    // 官服 res1049 的候选 26 显示，首次招募精二干员时降为精一满级。
    let capped = phase == 2;
    let (phase, level) = if capped {
        let level = *max_levels.get(usize::try_from(rarity).ok()?)?.get(1)?;
        (1, level)
    } else {
        (phase, source["level"].as_i64().unwrap_or(1))
    };
    let mut candidate = json!({
        "instId": index.to_string(),
        "charId": source["charId"].str_or_empty(),
        "favorPoint": dtnext_rules_core::favor::whole_points(source["favorPoint"].as_f64().unwrap_or(0.0)),
        "potentialRank": source["potentialRank"].i64_or_zero(),
        "mainSkillLvl": source["mainSkillLvl"].as_i64().unwrap_or(1),
        "level": level,
        "evolvePhase": phase,
        "skills": source.get("skills").cloned().unwrap_or_else(|| json!([])),
        "upgradePhase": 0,
        "isUpgrade": false,
        "isCure": false,
    });
    for field in ["equip", "currentEquip", "currentTmpl", "tmpl"] {
        if let Some(value) = source.get(field).filter(|value| !value.is_null()) {
            candidate[field] = value.clone();
        }
    }
    Some((candidate, capped))
}

pub(crate) fn build_recruit_candidate(
    source: &Value,
    index: usize,
    rarity: i64,
    population: i64,
    max_levels: &[Vec<i64>],
) -> Option<Value> {
    let (mut candidate, capped) = candidate_profile(source, index, rarity, max_levels)?;
    candidate["type"] = json!("NORMAL");
    candidate["skin"] = json!(source["skin"].str_or_empty());
    candidate["exp"] = json!(if capped { 0 } else { source["exp"].i64_or_zero() });
    candidate["defaultSkillIndex"] = json!(source["defaultSkillIndex"].i64_or_zero().max(0));
    candidate["upgradeLimited"] = json!(true);
    candidate["population"] = json!(population.max(0));
    candidate["charBuff"] = source.get("charBuff").cloned().unwrap_or_else(|| json!([]));
    candidate["troopInstId"] = json!(value_to_string(&source["instId"]));
    if !source["master"].is_null() {
        candidate["master"] = source["master"].clone();
    }
    Some(candidate)
}

pub(super) fn temporary_chance(pkg: &Package, current: &Value, theme: &str) -> f64 {
    // PRTS《集成战略》r448680 未公布基础概率；690cf020 的 pa 暂按倍率处理。
    let base = if matches!(crate::rogue_2_modes::investigation(current), Some(9..=12)) {
        0.30
    } else {
        0.10
    };
    let multiplier = current["inventory"]["relic"].object_entries()
        .filter(|(_, item)| item["used"] != true)
        .filter_map(|(_, item)| item["id"].as_str())
        .flat_map(|id| relic_buffs(pkg, theme, id).unwrap_or_default())
        .filter(|buff| buff.key == "recruit_extra_prob")
        .filter_map(|buff| buff.num("pa"))
        .fold(1.0, f64::max);
    (base * multiplier).min(1.0)
}

pub(super) fn temporary_pool(
    pkg: &Package,
    current: &Value,
    professions: &[&str],
    rarity: Option<i64>,
) -> Vec<String> {
    let predefined = pkg.rogue_root()
        .and_then(|root| root.table("Constant"))
        .and_then(|constant| constant.list("PredefinedChars"));
    let mut pool = dtnext_data::record::key_values(predefined)
        .filter(|(_, row)| match rarity {
            Some(_) => row.bool("CanBeFree") == Some(true),
            None => row.i64("RecruitType") == Some(6), // THIRD，罗德岛精英干员
        })
        .filter(|(id, _)| {
            !crate::mercenary::in_troop(current, id, false)
                && pkg.character(id).is_some_and(|ch| {
                    rarity.is_none_or(|rarity| dtnext_rules_core::character::character_rarity(&ch) == Some(rarity))
                        && record_profession(pkg, &ch).is_some_and(|role| professions.contains(&role))
                })
        })
        .map(|(id, _)| id.to_owned())
        .collect::<Vec<_>>();
    pool.sort_unstable();
    pool
}

pub(super) fn temporary_recruit_char(
    pkg: &Package,
    current: &Value,
    rarity: i64,
    professions: &[&str],
    rng_seed: u64,
) -> Option<String> {
    pick_n(rng_seed, &temporary_pool(pkg, current, professions, Some(rarity)), 1).pop()
}

pub(super) fn temporary_recruit_candidate(
    pkg: &Package,
    theme: &str,
    char_id: &str,
    index: usize,
    rarity: i64,
    direct_upgrade: bool,
    max_levels: &[Vec<i64>],
) -> Option<Value> {
    let source = crate::mercenary::character(pkg, char_id, 0)?;
    let mut candidate = if direct_upgrade {
        source
    } else {
        let mut candidate = build_recruit_candidate(&source, index, rarity, 0, max_levels)?;
        candidate["skin"] = json!(format!("{char_id}#1"));
        candidate
    };
    crate::starting_character::apply(
        pkg, theme, &mut candidate, crate::starting_character::Member { id: char_id, template: None },
        direct_upgrade, true,
    )?;
    let potential = pkg.character(char_id)?.i64("MaxPotentialLevel")?;
    candidate["instId"] = json!(index.to_string());
    candidate["type"] = json!("FREE");
    candidate["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg)?);
    candidate["potentialRank"] = json!(potential.saturating_sub(1));
    candidate["population"] = json!(0);
    candidate["isUpgrade"] = json!(false);
    candidate["isCure"] = json!(false);
    candidate["troopInstId"] = json!("0");
    Some(candidate)
}
