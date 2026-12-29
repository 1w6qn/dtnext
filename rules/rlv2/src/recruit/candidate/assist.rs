use super::candidate_profile;
use dtnext_rules_core::some_or;
use crate::recruit::*;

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
            if used.contains(char_id) || crate::mercenary::in_troop(&current, char_id, false) {
                continue;
            }
            let base_matches = dtnext_rules_core::character::char_profession(pkg, char_id).as_deref() == Some(profession);
            let alternative_professions = crate::recruit_effects::alternative_hope_professions(pkg, char_id, source, None);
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
                build_assist_recruit_candidate(next_index, source, rarity, &max_levels)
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
            let cost = crate::training_effects::hope_cost(
                state, pkg, &theme, char_id,
                base + band_effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false) + effects.cost_delta,
                false,
            );
            recruit["population"] = json!(cost.max(0));
            apply_assist_skills(source, &mut recruit);
            project_capped_skills(pkg, &mut recruit);
            crate::training_effects::project_char(state, &theme, char_id, &mut recruit);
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

fn apply_assist_skills(source: &Value, operator: &mut Value) {
    operator["defaultSkillIndex"] = json!(source["skillIndex"].i64_or_zero());
    if let Some(templates) = operator.get_mut("tmpl").and_then(Value::as_object_mut) {
        for (id, profile) in templates {
            if let Some(selected) = source["tmpl"][id]["skillIndex"].as_i64() {
                profile["defaultSkillIndex"] = json!(selected);
            }
        }
    }
}

fn build_assist_recruit_candidate(
    index: usize,
    source: &Value,
    rarity: i64,
    max_levels: &[Vec<i64>],
) -> Option<Value> {
    let (mut candidate, capped) = candidate_profile(source, index, rarity, max_levels)?;
    candidate["type"] = json!("ASSIST");
    candidate["skin"] = source["skinId"].clone();
    candidate["exp"] = json!(0);
    candidate["upgradeLimited"] = json!(capped);
    candidate["charBuff"] = json!([]);
    candidate["troopInstId"] = json!("0");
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
                && crate::recruit_effects::alternative_hope_professions(pkg, AMIYA, &result, None)
                    .iter()
                    .any(|candidate| candidate.template_id == form && candidate.profession == Some(profession))
        }
    } else {
        dtnext_rules_core::character::char_profession(pkg, assist_char_id).as_deref() == Some(profession)
    };
    if crate::mercenary::in_troop(&current, assist_char_id, false)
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
    let candle = mark_candle_ticket(&mut result, pkg, &theme, ticket_id);
    result["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg).or_internal("内容包缺少干员信赖上限")?);
    crate::training_effects::project_char(state, &theme, assist_char_id, &mut result);
    project_capped_skills(pkg, &mut result);
    let RecruitEntry { mut player, cost, mut troop, mut troop_chars } =
        prepare_recruit(&mut current, &result)?;
    let instance = next_troop_inst(state, &troop_chars)?;
    let troop_index = instance.to_string();
    if result["upgradeLimited"] == true {
        let source = source.or_internal("助战进阶快照缺失")?;
        let mut upgrade = source.clone();
        apply_assist_skills(source, &mut upgrade);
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
    troop_chars.insert(troop_index, recruited_member(&result, json!(instance)));
    troop["chars"] = Value::Object(troop_chars);

    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    ticket["assistList"] = json!({});
    ticket["starFriendAssistList"] = json!({});
    crate::settle::record_recruit(state, &theme, &player, &ticket, &result, cost)?;
    let upgrade = result["isUpgrade"].as_bool() == Some(true);
    ticket["result"] = result.clone();
    current["inventory"]["recruit"][ticket_index] = ticket;
    current["troop"] = troop;
    let module_before = current["module"].clone();
    if let Some(opening)=rules.opening {
        opening(state, pkg, &mut player, &result);
    }
    if let Some(track)=rules.recruited.filter(|_|!upgrade){track(pkg,&current,&mut player,&result);}
    if let Some(roster)=rules.roster{roster(state,pkg,&current,&mut player,upgrade)?;}
    crate::training_effects::after_recruit(state, pkg, &mut current, &mut player, &result, now, &mut pushes)?;
    if current["module"] != module_before {
        state.save_part("module", &current["module"])?;
    }

    remove_recruit_pending(&mut player, ticket_index);
    state.save_part("player", player)?;
    state.save_part("inventory", &current["inventory"])?;
    state.save_part("troop", &current["troop"])?;
    crate::archive::relics::note_roster(state, pkg, &current["game"], &current["troop"]["chars"])?;
    if let Some(refresh)=rules.troop_refresh{refresh(state,pkg)?;}
    if !upgrade {
        scrap::on_recruit(state)?;
        crate::collection::recruit(state, pkg, now, assist_char_id)?;
    }
    crate::training::recruit(state, &current, &result, candle)?;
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
