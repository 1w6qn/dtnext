//! 招募资格、希望消耗、技能上限与候选干员投影。

use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use super::*;

pub(super) fn profession_id(profession: &str) -> Option<i64> {
    match profession {
        "WARRIOR" => Some(0),
        "SNIPER" => Some(1),
        "TANK" => Some(2),
        "MEDIC" => Some(3),
        "SUPPORT" => Some(4),
        "CASTER" => Some(5),
        "SPECIAL" => Some(6),
        "PIONEER" => Some(9),
        _ => None,
    }
}

pub(super) const AMIYA: &str = "char_002_amiya";

/// 多职业券优先保留当前形态；单职业券选择与券一致的已解锁形态。
pub(super) fn amiya_ticket_form<'a>(
    source: &Value,
    base_matches: bool,
    forms: &'a [crate::rlv2::recruit_effects::HopeProfession<'a>],
    matches: impl Fn(i64) -> bool,
) -> Option<&'a str> {
    let current = source["currentTmpl"].as_str().unwrap_or(AMIYA);
    forms.iter().find(|form| form.template_id == current && matches(form.mask))
        .map(|form| form.template_id)
        .or_else(|| base_matches.then_some(AMIYA))
        .or_else(|| forms.iter().find(|form| matches(form.mask)).map(|form| form.template_id))
}

pub(super) fn project_amiya_ticket_form(pkg: &Package, source: &Value, form: &str) -> Option<Value> {
    let mut source = source.as_object()?.clone();
    let mut templates = source.get("tmpl").and_then(Value::as_object).cloned().unwrap_or_default();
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

pub(super) fn ticket_allows_profession(info: &Record<'_>, profession: &str) -> bool {
    let Some(id) = profession_id(profession) else {
        return false;
    };
    info.list("ProfessionList")
        .is_some_and(|list| (0..list.len()).any(|index| list.i64(index) == Some(id)))
}

pub(super) fn ticket_allows_rarity(info: &Record<'_>, rarity: i64) -> bool {
    info.list("RarityList")
        .is_some_and(|rarities| list_contains_i64(&rarities, rarity))
}

pub(in crate::rlv2) fn project_capped_skills(pkg: &Package, candidate: &mut Value) {
    let Some(phase) = candidate["evolvePhase"].as_i64().filter(|phase| *phase < 2) else {
        return;
    };
    let Some(char_id) = candidate["charId"].as_str().map(str::to_owned) else {
        return;
    };
    let level = candidate["level"].as_i64().unwrap_or(1);
    let base = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id);
    if let Some(available) = base.as_ref().and_then(|row| row.list("Skills")) {
        cap_skill_profile(pkg, &available, (phase, level), candidate);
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
    let Some(skills) = profile.get_mut("skills").and_then(Value::as_array_mut) else {
        return;
    };
    for (index, skill) in skills.iter_mut().enumerate() {
        let Some(skill) = skill.as_object_mut() else {
            continue;
        };
        let skill_id = skill.get("skillId").and_then(Value::as_str);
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
    if let Some(equip) = profile["currentEquip"].as_str()
        .and_then(|id| pkg.record(UNIEQUIP_TABLE, "EquipDict", id))
    {
        let required = (
            equip.i64("UnlockEvolvePhase").unwrap_or(0),
            equip.i64("UnlockLevel").unwrap_or(0),
        );
        if effective_level < required {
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
    let Some(tickets) = current.pointer_mut("/inventory/recruit").and_then(Value::as_object_mut)
    else {
        return;
    };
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
) -> crate::rlv2::blackstream_bands::RecruitEffects {
    let used =
        crate::ext::ext_get_i64(state, crate::rlv2::blackstream_bands::DIRECT_RECRUITS_USED).unwrap_or(0);
    crate::rlv2::blackstream_bands::recruit_effect(pkg, current, used)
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
            let rarity = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?.i64("Rarity")?;
            temporary_recruit_candidate(pkg, char_id, 0, rarity, true, &[])
        }
        Some("THIRD_LOW") => None,
        _ => owned_operator(state, operator),
    }
}

pub(super) fn difficulty_hope_delta(pkg: &Package, current: &Value, rarity: i64, initial: bool) -> i64 {
    if crate::rlv2::caerula_difficulty::grade(current) >= 4 {
        return i64::from(rarity >= 2);
    }
    if current["game"]["theme"].as_str() == Some("rogue_3")
        && current["game"]["mode"].as_str() == Some("NORMAL")
        && current["game"]["modeGrade"].as_i64().unwrap_or(0) >= 6
    {
        return i64::from(rarity >= 3);
    }
    if initial {
        0
    } else if current["game"]["theme"] == "rogue_1" {
        i64::from(current["game"]["mode"] == "NORMAL"
            && current["game"]["modeGrade"].as_i64().unwrap_or(0) >= 9
            && current["player"]["cursor"]["zone"].as_i64().unwrap_or(0) >= 4
            && rarity == 5)
    } else {
        crate::rlv2::blackstream_difficulty::recruit_hope_surcharge(pkg, current, rarity)
    }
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
    now: i64,
    ticket_index: &str,
    candidate_key: &str,
) -> crate::rlv2::recruit_effects::CandidateEffects {
    let theme = current
        .pointer("/game/theme")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if theme == "rogue_6" {
        return crate::rlv2::recruit_effects::CandidateEffects::default();
    }
    let excluded_once_slots = unavailable_once_relics(state, ticket_index);
    let limited_direct_used =
        crate::ext::ext_get_i64(state, crate::rlv2::blackstream_bands::DIRECT_RECRUITS_USED)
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
        seed(
            now,
            theme,
            &format!("recruit-effect|{ticket_index}|{candidate_key}"),
        ),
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

/// RecruitTickets / UpgradeTickets 的条目（都是 dict<string, Data>，dtnext-data 只暴露 list 视图）。
pub(super) fn recruit_ticket_info<'a>(detail: &Record<'a>, ticket_id: &str) -> Option<Record<'a>> {
    ticket_definition(detail, ticket_id).map(|(info, _)| info)
}

pub(super) fn ticket_definition<'a>(detail: &Record<'a>, ticket_id: &str) -> Option<(Record<'a>, bool)> {
    for field in ["RecruitTickets", "UpgradeTickets"] {
        let Some(list) = detail.list(field) else {
            continue;
        };
        for i in 0..list.len() {
            let Some(entry) = list.table(i) else { continue };
            if entry
                .str("Key")
                .map(|key| key == ticket_id)
                .unwrap_or(false)
            {
                return Some((entry.table("Value")?, field == "UpgradeTickets"));
            }
        }
    }
    None
}

pub(super) fn list_contains_i64(list: &List<'_>, value: i64) -> bool {
    for i in 0..list.len() {
        if list.i64(i) == Some(value) {
            return true;
        }
    }
    false
}

pub(super) fn mark_candle_ticket(result: &mut Value, pkg: &Package, theme: &str, ticket: &str) -> bool {
    let Some(buff) = crate::rlv2::training::candle_buff_for_ticket(pkg, theme, ticket) else {
        return false;
    };
    let mut buffs = result["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|value| value.as_str() == Some(buff)) {
        buffs.push(json!(buff));
        result["charBuff"] = json!(buffs);
    }
    true
}

/// ProfessionCategory is the mask of ProfessionID; PIONEER uses bit 9.
pub(super) fn profession_mask(list: &List<'_>) -> i64 {
    let mut mask = 0i64;
    for i in 0..list.len() {
        if let Some(id) = list.i64(i).filter(|id| (0..=9).contains(id)) {
            mask |= 1 << id;
        }
    }
    mask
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

/// 主账号干员 → 招募候选。技能在直升和其它招募效果确定最终精英阶段后投影。
pub(in crate::rlv2) fn build_recruit_candidate(
    source: &Value,
    index: usize,
    rarity_idx: i64,
    population: i64,
    max_levels: &[Vec<i64>],
) -> Value {
    let source_evolve = source
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.get("level").and_then(Value::as_i64).unwrap_or(1);
    let mut exp = source.get("exp").and_then(Value::as_i64).unwrap_or(0);
    // 首次招募精二干员：官方降为精一满级（参考实现 recruit.ts:424-431；抓包 res1049 候选 26）。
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
        json!(source.get("favorPoint").map(value_round_i64).unwrap_or(0)),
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
    obj.insert("upgradeLimited".into(), json!(true));
    obj.insert("upgradePhase".into(), json!(0));
    obj.insert("isUpgrade".into(), json!(false));
    obj.insert("isCure".into(), json!(false));
    obj.insert("population".into(), json!(population.max(0)));
    obj.insert(
        "charBuff".into(),
        source.get("charBuff").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert(
        "troopInstId".into(),
        json!(source
            .get("instId")
            .map(value_to_string)
            .unwrap_or_default()),
    );
    for key in ["master", "equip", "currentEquip", "currentTmpl", "tmpl"] {
        if let Some(value) = source.get(key) {
            if !value.is_null() {
                obj.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(obj)
}

pub(super) fn temporary_chance(pkg: &Package, current: &Value, theme: &str) -> f64 {
    // PRTS《集成战略》r448680 未公布基础概率；690cf020 的 pa 暂按倍率处理。
    let base = if matches!(crate::rlv2::caerula_modes::investigation(current), Some(9..=12)) {
        0.30
    } else {
        0.10
    };
    let multiplier = current["inventory"]["relic"].as_object().into_iter().flatten()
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
    professions: i64,
    rarity: Option<i64>,
) -> Vec<String> {
    let predefined = pkg
        .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant"))
        .and_then(|constant| constant.list("PredefinedChars"));
    let mut pool = dtnext_data::record::key_values(predefined)
        .filter(|(_, row)| match rarity {
            Some(_) => row.bool("CanBeFree") == Some(true),
            None => row.i64("RecruitType") == Some(6), // THIRD，罗德岛精英干员
        })
        .filter(|(id, _)| {
            !crate::rlv2::mercenary::in_troop(current, id, false)
                && pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id).is_some_and(|ch| {
                    rarity.is_none_or(|rarity| ch.i64("Rarity") == Some(rarity))
                        && ch.i64("Profession").is_some_and(|mask| mask & professions != 0)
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
    professions: i64,
    rng_seed: u64,
) -> Option<String> {
    pick_n(rng_seed, &temporary_pool(pkg, current, professions, Some(rarity)), 1).pop()
}

pub(super) fn temporary_recruit_candidate(
    pkg: &Package,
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
        let mut candidate = build_recruit_candidate(&source, index, rarity, 0, max_levels);
        candidate["skin"] = json!(format!("{char_id}#1"));
        candidate
    };
    let phase = candidate["evolvePhase"].as_i64().unwrap_or(1);
    for (skill, (_, unlock)) in candidate["skills"]
        .as_array_mut()?
        .iter_mut()
        .zip(official_skills(pkg, char_id))
    {
        skill["unlock"] = json!(i64::from(unlock <= phase));
        skill["specializeLevel"] = json!(if phase == 2 && unlock <= phase { 3 } else { 0 });
    }
    let equips = if phase == 2 { char_equips(pkg, char_id) } else { Vec::new() };
    if let Some(equip) = equips.last() {
        candidate["currentEquip"] = json!(equip.id);
        candidate["equip"] = Value::Object(
            equips
                .iter()
                .map(|equip| {
                    (
                        equip.id.clone(),
                        json!({"hide":0,"locked":0,"level":if equip.free_unlock() { 1 } else { 3 }}),
                    )
                })
                .collect(),
        );
    }
    let potential = pkg
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|row| row.i64("MaxPotentialLevel"))
        .unwrap_or(6);
    candidate["instId"] = json!(index.to_string());
    candidate["type"] = json!("FREE");
    candidate["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg));
    candidate["potentialRank"] = json!(potential.saturating_sub(1));
    candidate["population"] = json!(0);
    candidate["isUpgrade"] = json!(false);
    candidate["isCure"] = json!(false);
    candidate["troopInstId"] = json!("0");
    Some(candidate)
}
