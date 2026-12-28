use dtnext_rules_core::some_or;
use dtnext_data::enums::PROFESSION_ID;
use dtnext_rules_core::character::{record_profession, skill_unlock_requirement};
use super::*;

/// 多职业券优先保留当前形态；单职业券选择与券一致的已解锁形态。
pub(super) fn amiya_ticket_form<'a>(
    source: &Value,
    base_matches: bool,
    forms: &'a [crate::rlv2::recruit_effects::HopeProfession<'a>],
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

pub(in crate::rlv2) fn project_capped_skills(pkg: &Package, candidate: &mut Value) {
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
    let unlocked = |skill: &Value| skill["unlock"] == 1 || skill["unlock"] == true;
    let selected = preferred
        .filter(|&index| skills.get(index).is_some_and(unlocked))
        .or_else(|| skills.iter().position(unlocked))
        .map_or(-1, |index| index as i64);
    profile["defaultSkillIndex"] = json!(selected);
    if let Some(id) = profile["currentEquip"].as_str().filter(|id| !id.is_empty()) {
        let unlocked = dtnext_rules_core::equipment::lookup(pkg, id)
            .is_some_and(|(equip, _)| effective_level >= (equip.unlock_phase, equip.unlock_level));
        if !unlocked {
            profile["currentEquip"] = Value::Null;
        }
    }
}

pub fn repair_recruit_skills(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    crate::rlv2::training_effects::repair_emergency_machinist(state, pkg, current);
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
) -> crate::rlv2::rogue_6_bands::RecruitEffects {
    let used =
        crate::ext::ext_get_i64(state, crate::rlv2::rogue_6_bands::DIRECT_RECRUITS_USED).unwrap_or(0);
    crate::rlv2::rogue_6_bands::recruit_effect(pkg, current, used)
}

pub(in crate::rlv2) fn owned_operator(state: &mut PlayerState, result: &Value) -> Option<Value> {
    let id = result["charId"].as_str()?;
    state
        .get(&["troop", "chars"])?
        .as_object()?
        .values()
        .find(|ch| ch["charId"].as_str() == Some(id))
        .cloned()
}

pub(in crate::rlv2) fn upgrade_source(state: &mut PlayerState, pkg: &Package, operator: &Value) -> Option<Value> {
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
    crate::rlv2::difficulty_effects::current(pkg,current).recruit_cost(name,current["player"]["cursor"]["zone"].i64_or_zero(),initial)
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
    alternative_professions: &[crate::rlv2::recruit_effects::HopeProfession<'_>],
    best_profession_only: bool,
    upgrading: bool,
    ticket_index: &str,
    candidate_key: &str,
) -> crate::rlv2::recruit_effects::CandidateEffects {
    let theme = current["game"]["theme"].as_str()
        .unwrap_or_default();
    if theme == "rogue_6" {
        return crate::rlv2::recruit_effects::CandidateEffects::default();
    }
    let excluded_once_slots = unavailable_once_relics(state, ticket_index);
    let limited_direct_used =
        crate::ext::ext_get_i64(state, crate::rlv2::rogue_6_bands::DIRECT_RECRUITS_USED)
            .unwrap_or(0)
            .saturating_add(reserved_limited_direct_tickets(state, ticket_index));
    crate::rlv2::recruit_effects::candidate_effects(
        pkg,
        current,
        char_id,
        alternative_professions,
        best_profession_only,
        upgrading,
        recruit_zone_id(current).as_deref(),
        crate::rlv2::random::keyed(state, current, "recruit-effect", &format!("{ticket_index}|{candidate_key}")),
        limited_direct_used,
        &excluded_once_slots,
    )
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
    let buff = some_or!(crate::rlv2::training::candle_buff_for_ticket(pkg, theme, ticket), return false);
    let mut buffs = result["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|value| value.as_str() == Some(buff)) {
        buffs.push(json!(buff));
        result["charBuff"] = json!(buffs);
    }
    true
}

/// 存档里的数值可能是整数或浮点（favorPoint 历史数据有过小数）；客户端只接受 int。
pub(super) fn value_round_i64(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number.round() as i64))
        .unwrap_or(0)
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn recruit_level(source: &Value, rarity: i64, max_levels: &[Vec<i64>]) -> Option<(i64, i64, bool)> {
    let phase = source["evolvePhase"].i64_or_zero();
    // 官服 res1049 的候选 26 显示，首次招募精二干员时降为精一满级。
    if phase == 2 {
        let level = *max_levels.get(usize::try_from(rarity).ok()?)?.get(1)?;
        Some((1, level, true))
    } else {
        Some((phase, source["level"].as_i64().unwrap_or(1), false))
    }
}

fn copy_candidate_fields(candidate: &mut Value, source: &Value, fields: &[&str]) {
    for &field in fields {
        if let Some(value) = source.get(field).filter(|value| !value.is_null()) {
            candidate[field] = value.clone();
        }
    }
}

/// 技能在直升和其它招募效果确定最终精英阶段后投影。
pub(in crate::rlv2) fn build_recruit_candidate(
    source: &Value,
    index: usize,
    rarity: i64,
    population: i64,
    max_levels: &[Vec<i64>],
) -> Option<Value> {
    let (phase, level, capped) = recruit_level(source, rarity, max_levels)?;
    let mut candidate = json!({
        "instId": index.to_string(),
        "charId": source["charId"].str_or_empty(),
        "type": "NORMAL",
        "favorPoint": value_round_i64(&source["favorPoint"]),
        "potentialRank": source["potentialRank"].i64_or_zero(),
        "mainSkillLvl": source["mainSkillLvl"].as_i64().unwrap_or(1),
        "skin": source["skin"].str_or_empty(),
        "level": level,
        "exp": if capped { 0 } else { source["exp"].i64_or_zero() },
        "evolvePhase": phase,
        "defaultSkillIndex": source["defaultSkillIndex"].i64_or_zero().max(0),
        "skills": source.get("skills").cloned().unwrap_or_else(|| json!([])),
        "upgradeLimited": true,
        "upgradePhase": 0,
        "isUpgrade": false,
        "isCure": false,
        "population": population.max(0),
        "charBuff": source.get("charBuff").cloned().unwrap_or_else(|| json!([])),
        "troopInstId": value_to_string(&source["instId"]),
    });
    copy_candidate_fields(&mut candidate, source, &["master", "equip", "currentEquip", "currentTmpl", "tmpl"]);
    Some(candidate)
}

pub(super) fn temporary_chance(pkg: &Package, current: &Value, theme: &str) -> f64 {
    // PRTS《集成战略》r448680 未公布基础概率；690cf020 的 pa 暂按倍率处理。
    let base = if matches!(crate::rlv2::rogue_2_modes::investigation(current), Some(9..=12)) {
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
            !crate::rlv2::mercenary::in_troop(current, id, false)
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
    let source = crate::rlv2::mercenary::character(pkg, char_id, 0)?;
    let mut candidate = if direct_upgrade {
        source
    } else {
        let mut candidate = build_recruit_candidate(&source, index, rarity, 0, max_levels)?;
        candidate["skin"] = json!(format!("{char_id}#1"));
        candidate
    };
    crate::rlv2::starting_character::apply(
        pkg, theme, &mut candidate, crate::rlv2::starting_character::Member { id: char_id, template: None },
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

pub(in crate::rlv2) mod assist {
    use super::{copy_candidate_fields, recruit_level};
    use dtnext_rules_core::some_or;
    use crate::rlv2::recruit::*;

    fn ticket_allows_assist(current: &Value, ticket: &Value) -> bool {
        current["player"]["state"] == "INIT"
            && ticket.field_bool("needAssist") == Some(true)
            && (!current["game"]["theme"].as_str().and_then(policy::of).is_some_and(|p|p.recruit.wait_for_initial_group)
                || ticket["index"]
                    .as_str()
                    .is_some_and(|id| rogue_6_initial_ticket_ready(current, id)))
    }

    pub fn get_ticket_assist_list(
        state: &mut PlayerState,
        pkg: &Package,
        ticket_index: &str,
        profession: &str,
        profiles: &[Value],
    ) -> RuleResult<bool> {
        let theme = common::require_theme(state)?;
        let Some(ticket_id) = state.get_str(&["rlv2", "current", "inventory", "recruit", ticket_index, "id"])
        else {
            return Ok(false);
        };
        let detail = common::theme_detail(pkg, &theme)?;
        let info = some_or!(recruit_ticket_info(&detail, &ticket_id), return Ok(false));
        if !ticket_professions(pkg, &info).contains(&profession) {
            return Ok(false);
        }
        let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
        let ticket = &current["inventory"]["recruit"][ticket_index];
        if ticket.field_i64("state") != Some(1)
            || !ticket_allows_assist(&current, ticket)
        {
            return Ok(false);
        }

        let constants = pkg.root(GAME_DATA_TABLE);
        let max_levels = constants
            .and_then(|record| record.int_lists("MaxLevel"))
            .or_internal("干员等级上限配置缺失")?;
        let band_effects = band_recruit_effect(state, pkg, &current);
        let ticket_direct = activation::native_ticket_direct_upgrade(&detail, &theme, &ticket_id);
        let initial = ticket["from"].as_str() == Some("initial");
        let limit = constants
            .and_then(|record| record.i64("MaxSquadAssistDisplayNum"))
            .and_then(|limit| usize::try_from(limit).ok())
            .or_internal("助战干员展示上限无效")?;
        let mut normal = Vec::new();
        let mut stars = Vec::new();
        let mut used = BTreeSet::new();
        let mut next_index = 0;
        let mut once_slots_by_option = BTreeMap::new();
        let mut limited_direct_options = Vec::new();
        for orig in profiles {
            let uid = some_or!(orig.field_str("uid"), continue);
            let list = if orig["isStarFriend"].as_bool() == Some(true) {
                &mut stars
            } else {
                &mut normal
            };
            let slots = some_or!(orig["assistCharList"].as_array(), continue);
            for (slot, source) in slots.iter().enumerate() {
                if list.len() >= limit {
                    break;
                }
                let char_id = some_or!(source["charId"].as_str(), continue);
                if used.contains(char_id) || crate::rlv2::mercenary::in_troop(&current, char_id, false) {
                    continue;
                }
                let base_matches = dtnext_rules_core::character::char_profession(pkg, char_id).as_deref() == Some(profession);
                let alternative_professions = crate::rlv2::recruit_effects::alternative_hope_professions(pkg, char_id, source, None);
                let projected;
                let source = if char_id == AMIYA {
                    let Some(form) = amiya_ticket_form(source, base_matches, &alternative_professions, &[profession])
                        else { continue; };
                    if source["currentTmpl"].as_str().unwrap_or(AMIYA) == form {
                        source
                    } else {
                        let Some(adjusted) = project_amiya_ticket_form(pkg, source, form) else { continue; };
                        projected = adjusted;
                        &projected
                    }
                } else if base_matches {
                    source
                } else {
                    continue;
                };
                let Some(rarity) = dtnext_rules_core::character::char_rarity(pkg, char_id)
                    .filter(|&rarity| ticket_allows_rarity(&info, rarity))
                else {
                    continue;
                };
                let hope = base_hope(&theme, rarity, false);
                let Some(mut recruit) =
                    build_assist_recruit_candidate(next_index, source, rarity, hope, &max_levels)
                else {
                    continue;
                };
                let best_profession_only = char_id == AMIYA;
                let base = hope
                    + policy::require(&theme)?.recruit.operator_discount.map_or(0, |delta| delta(&theme, source))
                    + difficulty_hope_delta(pkg, &current, rarity, initial);
                let effect_key = format!("assist:{profession}:{uid}:{char_id}");
                let effects = candidate_effects(
                    state, pkg, &current, char_id, &alternative_professions,
                    best_profession_only, false, ticket_index, &effect_key,
                );
                if !effects.recruit_cost_once_slots.is_empty() {
                    once_slots_by_option.insert(effect_key.clone(), effects.recruit_cost_once_slots);
                }
                if (ticket_direct || effects.direct_upgrade) && source["evolvePhase"].as_i64() == Some(2) {
                    project_direct_upgrade(source, &mut recruit);
                    if !ticket_direct && effects.limited_direct_upgrade {
                        limited_direct_options.push(effect_key);
                    }
                }
                let cost = crate::rlv2::training_effects::hope_cost(
                    state, pkg, &theme, char_id,
                    base + band_effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false) + effects.cost_delta,
                    false,
                );
                recruit["population"] = json!(cost.max(0));
                project_capped_skills(pkg, &mut recruit);
                crate::rlv2::training_effects::project_char(state, &theme, char_id, &mut recruit);
                let mut shown = orig.clone();
                shown["assistSlotIndex"] = json!(slot);
                // 原生候选卡片读取 orig 的对应槽位；实际招募使用同一形态的 recruit。
                shown["assistCharList"][slot] = source.clone();
                list.push(json!({ "orig": shown, "recruit": recruit }));
                used.insert(char_id);
                next_index += 1;
            }
        }

        let offered = !normal.is_empty() || !stars.is_empty();
        let ticket = &mut current["inventory"]["recruit"][ticket_index];
        for (key, entries) in [("assistList", normal), ("starFriendAssistList", stars)] {
            if !ticket[key].is_object() {
                ticket[key] = json!({});
            }
            ticket[key][profession] = Value::Array(entries);
        }
        state.save_part("inventory", current["inventory"].take())?;
        save_ticket_recruit_effects(
            state,
            ticket_index,
            &once_slots_by_option,
            &limited_direct_options,
            Some(&format!("assist:{profession}:")),
        )?;
        Ok(offered)
    }

    fn build_assist_recruit_candidate(
        index: usize,
        source: &Value,
        rarity: i64,
        hope: i64,
        max_levels: &[Vec<i64>],
    ) -> Option<Value> {
        let (phase, level, capped) = recruit_level(source, rarity, max_levels)?;
        let mut candidate = json!({
            "instId": index.to_string(),
            "type": "ASSIST",
            "population": hope,
            "isUpgrade": false,
            "charId": source["charId"],
            "evolvePhase": phase,
            "level": level,
            "exp": 0,
            "favorPoint": value_round_i64(&source["favorPoint"]),
            "potentialRank": source["potentialRank"].i64_or_zero(),
            "mainSkillLvl": source["mainSkillLvl"].as_i64().unwrap_or(1),
            "skills": source.get("skills").cloned().unwrap_or_else(|| json!([])),
            "defaultSkillIndex": 0,
            "skin": source["skinId"],
            "upgradeLimited": capped,
            "upgradePhase": 0,
            "charBuff": [],
            "isCure": false,
            "troopInstId": "0",
        });
        copy_candidate_fields(&mut candidate, source, &["currentEquip", "equip", "currentTmpl", "tmpl"]);
        Some(candidate)
    }

    pub fn recruit_assist_char(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        ticket_index: &str,
        profession: &str,
        assist_uid: &str,
        assist_char_id: &str,
    ) -> RuleResult<RecruitOutcome> {
        resolve_recruit(state, pkg, |candidate| {
            recruit_assist_char_inner(candidate, pkg, now, ticket_index, profession, assist_uid, assist_char_id)
        })
    }

    fn recruit_assist_char_inner(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        ticket_index: &str,
        profession: &str,
        assist_uid: &str,
        assist_char_id: &str,
    ) -> RuleResult<RecruitOutcome> {
        let theme = common::require_theme(state)?;
        let rules=policy::require(&theme)?.recruit;
        let detail = common::theme_detail(pkg, &theme)?;
        let mut current = common::require_current(state)?;
        let mut ticket = current["inventory"]["recruit"][ticket_index].clone();
        if let Some(outcome) = RecruitOutcome::inactive(&ticket) {
            return Ok(outcome);
        }
        if !ticket_allows_assist(&current, &ticket) {
            return Ok(RecruitOutcome::default());
        }
        let ticket_id = ticket.field_str("id").unwrap_or_default();
        let info = some_or!(recruit_ticket_info(&detail, ticket_id), return Ok(RecruitOutcome::default()));
        if !ticket_professions(pkg, &info).contains(&profession) {
            return Ok(RecruitOutcome::default());
        }
        let Some(cached) = ["starFriendAssistList", "assistList"]
            .into_iter()
            .filter_map(|key| ticket[key][profession].as_array())
            .flatten()
            .find(|entry| {
                entry["orig"]["uid"] == assist_uid && entry["recruit"]["charId"] == assist_char_id
            })
        else {
            return Ok(RecruitOutcome::default());
        };
        let mut result = cached["recruit"].clone();
        let matching_profession = if assist_char_id == AMIYA
        {
            let form = result["currentTmpl"].as_str().unwrap_or(AMIYA);
            if form == AMIYA {
                dtnext_rules_core::character::char_profession(pkg, AMIYA).as_deref() == Some(profession)
            } else {
                result["tmpl"][form].is_object()
                    && crate::rlv2::recruit_effects::alternative_hope_professions(pkg, AMIYA, &result, None)
                        .iter()
                        .any(|candidate| candidate.template_id == form && candidate.profession == Some(profession))
            }
        } else {
            dtnext_rules_core::character::char_profession(pkg, assist_char_id).as_deref() == Some(profession)
        };
        if crate::rlv2::mercenary::in_troop(&current, assist_char_id, false)
            || !matching_profession
            || !dtnext_rules_core::character::char_rarity(pkg, assist_char_id)
                .is_some_and(|rarity| ticket_allows_rarity(&info, rarity))
        {
            return Ok(RecruitOutcome::default());
        }
        // 助战进阶沿用展示时的好友快照。
        let orig = &cached["orig"];
        let source = orig["assistSlotIndex"].as_u64()
            .and_then(|slot| orig["assistCharList"].get(slot as usize))
            .filter(|source| source["charId"] == assist_char_id && source["evolvePhase"] == 2);
        if activation::native_ticket_direct_upgrade(&detail, &theme, ticket_id) {
            if let Some(source) = source {
                project_direct_upgrade(source, &mut result);
            }
        }
        let candle = mark_candle_ticket(&mut result, pkg, &theme, ticket_id);
        result["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg).or_internal("内容包缺少干员信赖上限")?);
        crate::rlv2::training_effects::project_char(state, &theme, assist_char_id, &mut result);
        project_capped_skills(pkg, &mut result);
        let RecruitEntry { mut player, cost, mut troop, mut troop_chars } =
            prepare_recruit(&mut current, &result)?;
        let troop_index = next_troop_inst(state, &troop_chars)?.to_string();
        if result["upgradeLimited"] == true {
            let mut upgrade = source.or_internal("助战进阶快照缺失")?.clone();
            upgrade["skin"] = result["skin"].clone();
            upgrade["favorPoint"] = result["favorPoint"].clone();
            upgrade["exp"] = json!(0);
            crate::ext::ext_set(state, &["rlv2", "run", "assistUpgrade", &troop_index], upgrade)?;
        }
        let mut pushes = Vec::new();
        if let Some(bind) = rules.bind {
            let upgrade = result["isUpgrade"] == true;
            bind(pkg, &mut current, ticket_id, upgrade, &mut result, &troop_index, &mut pushes);
        }
        let mut troop_char = result.clone();
        if let Some(object) = troop_char.as_object_mut() {
            for key in [
                "population",
                "troopInstId",
                "isUpgrade",
                "isCure",
                "currentEquip",
                "equip",
            ] {
                object.remove(key);
            }
            object.insert("instId".into(), json!(troop_index));
        }
        troop_chars.insert(troop_index, troop_char);
        troop["chars"] = Value::Object(troop_chars);

        ticket["state"] = json!(2);
        ticket["list"] = json!([]);
        ticket["assistList"] = json!({});
        ticket["starFriendAssistList"] = json!({});
        record_recruit(state, &current, &ticket, &result, cost)?;
        let upgrade = result["isUpgrade"].as_bool() == Some(true);
        ticket["result"] = result.clone();
        current["inventory"]["recruit"][ticket_index] = ticket;
        current["troop"] = troop;
        let module_before = current["module"].clone();
        if let Some(opening)=rules.opening {
            opening(
                state,
                pkg,
                &mut player,
                &result,
                cost,
                upgrade,
                true,
                false,
            );
        }
        if let Some(track)=rules.recruited.filter(|_|!upgrade){track(pkg,&current,&mut player,&result);}
        if let Some(roster)=rules.roster{roster(state,pkg,&current,&mut player,upgrade)?;}
        crate::rlv2::training_effects::after_recruit(state, pkg, &mut current, &mut player, &result, now, &mut pushes)?;
        if current["module"] != module_before {
            state.save_part("module", &current["module"])?;
        }

        remove_recruit_pending(&mut player, ticket_index);
        state.save_part("player", player)?;
        state.save_part("inventory", &current["inventory"])?;
        state.save_part("troop", &current["troop"])?;
        crate::rlv2::rogue_1::endings::note_archive_roster(state, pkg, &current["game"], &current["troop"]["chars"])?;
        if let Some(refresh)=rules.troop_refresh{refresh(state,pkg)?;}
        scrap::on_recruit(state)?;
        crate::rlv2::training::recruit(state, &current, &result, candle)?;
        crate::rlv2::collection::recruit(state, pkg, now, assist_char_id)?;
        finish_ticket_recruit_effects(
            state,
            ticket_index,
            Some(&format!(
                "assist:{profession}:{assist_uid}:{assist_char_id}"
            )),
            true,
        )?;
        Ok(RecruitOutcome {
            chars: vec![result],
            pushes,
            changed: true,
        })
    }
}
