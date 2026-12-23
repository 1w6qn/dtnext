use dtnext_rules_core::some_or;
use dtnext_data::enums::PROFESSION_ID;
use dtnext_rules_core::character::record_profession;
use super::*;

pub(super) const AMIYA: &str = "char_002_amiya";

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

pub fn repair_recruit_skills(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    if crate::ext::ext_get(state, &["rlv2", "battle"]).is_some_and(|battle| !battle.is_null()) { return; }
    crate::rlv2::training_effects::repair_emergency_machinist(state, pkg, current);
    if let Some(chars) = current.pointer_mut("/troop/chars").and_then(Value::as_object_mut) {
        for operator in chars.values_mut().filter(|c| CharacterOrigin::of(c) == CharacterOrigin::Owned) {
            project_capped_skills(pkg, operator);
        }
    }
    // Published options, assist pages and ticket results belong to the ticket, not the live catalogue.
}

pub(super) fn band_recruit_effect(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value, ticket: &str,
) -> crate::rlv2::rogue_6_bands::RecruitEffects {
    let used =
        crate::ext::ext_get_i64(state, crate::rlv2::rogue_6_bands::DIRECT_RECRUITS_USED).unwrap_or(0);
    crate::rlv2::rogue_6_bands::recruit_effect(pkg,current,used.saturating_add(reserved_limited_direct_tickets(state,ticket)))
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
    match CharacterOrigin::of(operator) {
        CharacterOrigin::Support => {
            let inst = value_to_string(&operator["instId"]);
            crate::ext::ext_get(state, &["rlv2", "run", "assistUpgrade", &inst])
                .filter(|source| source["charId"] == char_id)
        }
        CharacterOrigin::Temporary => {
            let rarity = dtnext_rules_core::character::character_rarity(&pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?)?;
            let theme = current_theme(state)?;
            temporary_recruit_candidate(pkg, &theme, char_id, 0, rarity, true, &[])
        }
        CharacterOrigin::Owned => owned_operator(state, operator),
        CharacterOrigin::Monthly => Some(operator.clone()),
        CharacterOrigin::Reserve | CharacterOrigin::Mercenary | CharacterOrigin::Other => None,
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
    draw: u64,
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
        draw,
        limited_direct_used,
        &excluded_once_slots,
    )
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
pub(in crate::rlv2) fn value_round_i64(value: &Value) -> i64 {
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

pub(super) fn temporary_chance(pkg: &Package, current: &Value, theme: &str) -> f64 {
    // PRTS《集成战略》r448680 未公布基础概率；690cf020 的 pa 暂按倍率处理。
    // The base is not an original-package probability. An ordinary run must
    // not silently roll the legacy simulator estimate. Guaranteed native
    // ExtraFreeRarity/ExtraEliteNum offers do not use this branch.
    if !pkg.allows_custom_rlv2_rules() {return 0.0;}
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
                && pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id).is_some_and(|ch| {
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
        let mut candidate = build_recruit_candidate(&source, index, rarity, 0, max_levels);
        candidate["skin"] = json!(format!("{char_id}#1"));
        candidate
    };
    crate::rlv2::starting_character::apply(
        pkg, theme, &mut candidate, crate::rlv2::starting_character::Member { id: char_id, template: None },
        direct_upgrade, true,
    )?;
    let potential = pkg
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|row| row.i64("MaxPotentialLevel"))
        .unwrap_or(6);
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
    use dtnext_rules_core::some_or;
    use crate::rlv2::recruit::*;

    fn ticket_allows_assist(current: &Value, ticket: &Value) -> bool {
        current
            .get("player")
            .and_then(|player| player.get("state"))
            .and_then(Value::as_str)
            == Some("INIT")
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
        let Some(ticket_id) = state
            .get(&[
                "rlv2",
                "current",
                "inventory",
                "recruit",
                ticket_index,
                "id",
            ])
            .and_then(|value| value.as_str().map(str::to_string))
        else {
            return Ok(false);
        };
        let detail = common::theme_detail(pkg, &theme)?;
        let info = some_or!(recruit_ticket_info(&detail, &ticket_id), return Ok(false));
        if !ticket_professions(pkg, &info).contains(&profession) {
            return Ok(false);
        }
        let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
        let Some(mut ticket) = current
            .get("inventory")
            .and_then(|value| value.get("recruit"))
            .and_then(|value| value.get(ticket_index))
            .cloned()
        else {
            return Ok(false);
        };
        if ticket.field_i64("state") != Some(1)
            || !ticket_allows_assist(&current, &ticket)
        {
            return Ok(false);
        }

        let max_levels = pkg
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
            .and_then(|record| record.int_lists("MaxLevel"))
            .unwrap_or_default();
        let band_effects = band_recruit_effect(state, pkg, &current, ticket_index);
        let ticket_direct = activation::native_ticket_direct_upgrade(pkg, &detail, &theme, &ticket_id);
        let initial = ticket["from"].as_str() == Some("initial");
        let limit = pkg
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
            .and_then(|record| record.i64("MaxSquadAssistDisplayNum"))
            .and_then(|limit| usize::try_from(limit).ok())
            .unwrap_or(0);
        let mut normal = Vec::new();
        let mut stars = Vec::new();
        let mut used = BTreeSet::new();
        let random = RunRandom::load(state)?;
        let mut next_index = 0;
        let mut once_slots_by_option = BTreeMap::new();
        let mut limited_direct_options = Vec::new();
        let revision = crate::rlv2::recruit_effects::hope_pricing_revision(state);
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
                if used.contains(char_id) {
                    continue;
                }
                if crate::rlv2::mercenary::in_troop(&current, char_id, false) {
                    continue;
                }
                let base_matches = dtnext_rules_core::character::char_profession(pkg, char_id).as_deref() == Some(profession);
                let alternative_professions = if revision >= 2 {
                    crate::rlv2::recruit_effects::alternative_hope_professions(pkg, char_id, source, None)
                } else {
                    Vec::new()
                };
                let projected;
                let source = if revision >= 3 && char_id == AMIYA {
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
                let rarity = pkg
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                    .and_then(|row| dtnext_rules_core::character::character_rarity(&row));
                if !rarity.is_some_and(|rarity| ticket_allows_rarity(&info, rarity)) {
                    continue;
                }
                let Some(mut recruit) =
                    build_assist_recruit_candidate(pkg, &theme, next_index, source, &max_levels)
                else {
                    continue;
                };
                if let Some(rarity) = rarity {
                    let new_pricing = revision >= 2;
                    let best_profession_only = revision >= 3 && char_id == AMIYA;
                    let effects = candidate_effects(
                        state,
                        pkg,
                        &current,
                        char_id,
                        &alternative_professions,
                        best_profession_only,
                        false,
                        ticket_index,
                        random.derive(RngDomain::Recruit,&[&theme,ticket_index,&ticket_id,"assist-effect",profession,uid,char_id]),
                    );
                    let effect_key = format!("assist:{profession}:{uid}:{char_id}");
                    if !effects.recruit_cost_once_slots.is_empty() {
                        once_slots_by_option
                            .insert(effect_key.clone(), effects.recruit_cost_once_slots);
                    }
                    if (ticket_direct || effects.direct_upgrade) && recruit["upgradeLimited"] == true {
                        project_direct_upgrade(source, &mut recruit);
                        if !ticket_direct && effects.limited_direct_upgrade {
                            limited_direct_options.push(effect_key);
                        }
                    }
                    let cost = HopeQuote::for_option(state,pkg,&current,HopeTerms {
                        theme: &theme, rarity, source, promote:false, waive_base:false, initial,
                        use_operator_discount: new_pricing, stash_discount: 0,
                        effect_delta: band_effects.hope_delta(pkg,char_id,&alternative_professions,best_profession_only,false)
                            .saturating_add(effects.cost_delta),
                    })?;
                    recruit["population"] = json!(cost.0);
                }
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
        for (key, entries) in [("assistList", normal), ("starFriendAssistList", stars)] {
            if !ticket[key].is_object() {
                ticket[key] = json!({});
            }
            ticket[key][profession] = Value::Array(entries);
        }
        current["inventory"]["recruit"][ticket_index] = ticket;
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
        pkg: &Package,
        theme: &str,
        index: usize,
        source: &Value,
        max_levels: &[Vec<i64>],
    ) -> Option<Value> {
        let char_id = source.field_str("charId")?;
        let character = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
        let rarity = dtnext_rules_core::character::character_rarity(&character)?;
        let mut candidate=build_recruit_candidate(source,index,rarity,base_hope(theme,rarity,false),max_levels);
        candidate["type"]=json!("ASSIST");
        candidate["skin"]=source.get("skinId").cloned().unwrap_or(Value::Null);
        candidate["exp"]=json!(0);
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
        RunTxn::decide(state,|candidate|{
            let outcome=recruit_assist_char_inner(candidate,pkg,now,ticket_index,profession,assist_uid,assist_char_id)?;
            if !outcome.changed { return Ok(Decision::Unchanged(outcome)); }
            refresh_recruit_progress(candidate,pkg)?;
            Ok(Decision::Commit(outcome))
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
        let mut inventory = some_or!(current.get("inventory").cloned(), return Ok(RecruitOutcome::empty()));
        let mut recruit = some_or!(inventory.field_object("recruit").cloned(), return Ok(RecruitOutcome::empty()));
        let mut ticket = some_or!(recruit.get(ticket_index).cloned(), return Ok(RecruitOutcome::empty()));
        if ticket.field_i64("state") == Some(2) {
            let result = ticket.get("result").cloned().unwrap_or(Value::Null);
            return Ok(if result.is_null() {
                RecruitOutcome::empty()
            } else {
                RecruitOutcome {
                    chars: vec![result],
                    ..Default::default()
                }
            });
        }
        if ticket.field_i64("state") != Some(1) {
            return Ok(RecruitOutcome::empty());
        }
        if !ticket_allows_assist(&current, &ticket) {
            return Ok(RecruitOutcome::empty());
        }
        let ticket_id = ticket.field_str("id").unwrap_or_default();
        let info = some_or!(recruit_ticket_info(&detail, ticket_id), return Ok(RecruitOutcome::empty()));
        if !ticket_professions(pkg, &info).contains(&profession) {
            return Ok(RecruitOutcome::empty());
        }
        let Some(cached) = ["starFriendAssistList", "assistList"]
            .into_iter()
            .filter_map(|key| ticket[key][profession].as_array())
            .flatten()
            .find(|entry| {
                entry
                    .get("orig")
                    .and_then(|orig| orig.get("uid"))
                    .and_then(Value::as_str)
                    == Some(assist_uid)
                    && entry
                        .get("recruit")
                        .and_then(|recruit| recruit.get("charId"))
                        .and_then(Value::as_str)
                        == Some(assist_char_id)
            })
        else {
            return Ok(RecruitOutcome::empty());
        };
        let mut result = some_or!(cached.get("recruit").cloned(), return Ok(RecruitOutcome::empty()));
        let matching_profession = if crate::rlv2::recruit_effects::hope_pricing_revision(state) >= 3
            && assist_char_id == AMIYA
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
            || !pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, assist_char_id)
                .and_then(|row| dtnext_rules_core::character::character_rarity(&row))
                .is_some_and(|rarity| ticket_allows_rarity(&info, rarity))
        {
            return Ok(RecruitOutcome::empty());
        }
        // Reapply the deterministic ticket capability to the original assistance
        // snapshot, not to the operator on this account, and keep the ASSIST origin.
        if activation::native_ticket_direct_upgrade(pkg, &detail, &theme, ticket_id) {
            let orig = &cached["orig"];
            if let Some(source) = orig["assistSlotIndex"].as_u64()
                .and_then(|slot| orig["assistCharList"].get(slot as usize))
                .filter(|source| source["charId"] == assist_char_id)
            {
                project_direct_upgrade(source, &mut result);
            }
        }
        let candle = mark_candle_ticket(&mut result, pkg, &theme, ticket_id);
        result["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg).or_internal("内容包缺少干员信赖上限")?);
        crate::rlv2::training_effects::project_char(state, &theme, assist_char_id, &mut result);
        project_capped_skills(pkg, &mut result);
        let RecruitEntry { mut player, cost, mut troop, mut troop_chars } =
            prepare_recruit(&mut current, &result)?;
        let troop_index = next_troop_inst(state, &troop_chars)?;
        if result["upgradeLimited"] == true {
            let orig = &cached["orig"];
            let source = orig["assistSlotIndex"].as_u64()
                .and_then(|slot| orig["assistCharList"].get(slot as usize))
                .filter(|source| source["charId"] == assist_char_id)
                .or_internal("助战进阶快照缺失")?;
            let mut upgrade = source.clone();
            upgrade["skin"] = result["skin"].clone();
            upgrade["favorPoint"] = result["favorPoint"].clone();
            upgrade["exp"] = json!(0);
            crate::ext::ext_set(state, &["rlv2", "run", "assistUpgrade", &troop_index.to_string()], upgrade)?;
        }
        let mut pushes = Vec::new();
        if let Some(bind)=rules.bind {
            current["inventory"]=inventory;
            let upgrade=result["isUpgrade"].as_bool()==Some(true);
            bind(
                pkg,
                &mut current,
                ticket["id"].str_or_empty(),
                upgrade,
                &mut result,
                &troop_index.to_string(),
                &mut pushes,
            );
            inventory = current["inventory"].take();
        }
        let troop_char = deploy_from_quote(&result, &troop_index.to_string(), None, RecruitAction::Hire);
        troop_chars.insert(troop_index.to_string(), troop_char);
        troop["chars"] = Value::Object(troop_chars);

        close_ticket(&mut ticket, Some(&result));
        record_recruit(state, pkg, &current, &ticket, &result, cost)?;
        let upgrade = result["isUpgrade"].as_bool() == Some(true);
        rules.count(state,&ticket,upgrade,false);
        if !upgrade {
            rules.record_profession(state, pkg, &result);
        }
        recruit.insert(ticket_index.to_string(), ticket);
        inventory["recruit"] = Value::Object(recruit);
        current["inventory"] = inventory;
        current["troop"] = troop;
        let module_before = current["module"].clone();
        if let Some(opening)=rules.opening {
            opening(
                state,
                pkg,
                &mut player,
                &result,
                cost,
                false,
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
        current["player"]=player;
        finish_ticket_recruit_effects(state,ticket_index,Some(&format!("assist:{profession}:{assist_uid}:{assist_char_id}")),true)?;
        publish_waiting_buff(state,pkg,&mut current)?;
        state.save_part("player", &current["player"])?;
        state.save_part("inventory", &current["inventory"])?;
        state.save_part("troop", &current["troop"])?;
        crate::rlv2::rogue_1::endings::note_archive_roster(state, pkg, &current["game"], &current["troop"]["chars"])?;
        if let Some(refresh)=rules.troop_refresh{refresh(state,pkg)?;}
        scrap::on_recruit(state)?;
        crate::rlv2::training::recruit(state, &current, &result, candle)?;
        crate::rlv2::collection::recruit(state, pkg, now, assist_char_id)?;
        Ok(RecruitOutcome {
            chars: vec![result],
            pushes,
            changed: true,
        })
    }
}
