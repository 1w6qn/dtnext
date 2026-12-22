use dtnext_rules_core::some_or;
use super::*;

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
) -> RuleResult {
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
        return Ok(());
    };
    let detail = common::theme_detail(pkg, &theme)?;
    let info = some_or!(recruit_ticket_info(&detail, &ticket_id), return Ok(()));
    if !ticket_professions(pkg, &info).contains(&profession) {
        return Ok(());
    }
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
    let Some(mut ticket) = current
        .get("inventory")
        .and_then(|value| value.get("recruit"))
        .and_then(|value| value.get(ticket_index))
        .cloned()
    else {
        return Ok(());
    };
    if ticket.field_i64("state") != Some(1)
        || !ticket_allows_assist(&current, &ticket)
    {
        return Ok(());
    }

    let max_levels = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .unwrap_or_default();
    let band_effects = band_recruit_effect(state, pkg, &current);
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
                let base = base_hope(&theme, rarity, false)
                    + if new_pricing { policy::require(&theme).ok().and_then(|p|p.recruit.operator_discount).map_or(0,|delta|delta(&theme,source)) } else { 0 };
                let base = base + difficulty_hope_delta(pkg, &current, rarity, initial);
                let effects = candidate_effects(
                    state,
                    pkg,
                    &current,
                    char_id,
                    &alternative_professions,
                    best_profession_only,
                    false,
                    0,
                    ticket_index,
                    &format!("assist:{profession}:{uid}:{char_id}"),
                );
                let effect_key = format!("assist:{profession}:{uid}:{char_id}");
                if !effects.recruit_cost_once_slots.is_empty() {
                    once_slots_by_option
                        .insert(effect_key.clone(), effects.recruit_cost_once_slots);
                }
                if (ticket_direct || effects.direct_upgrade) && source["evolvePhase"].as_i64() == Some(2) {
                    project_direct_upgrade(source, &mut recruit);
                    if !ticket_direct && effects.limited_direct_upgrade {
                        limited_direct_options.push(effect_key);
                    }
                }
                let cost = crate::rlv2::training_effects::hope_cost(
                    state,
                    pkg,
                    &theme,
                    char_id,
                    base + band_effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false) + effects.cost_delta,
                    false,
                );
                recruit["population"] = json!(cost.max(0));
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
    Ok(())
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
    let source_evolve = source.field_i64("evolvePhase")
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.field_i64("level").unwrap_or(1);
    if source_evolve == 2 {
        evolve_phase = 1;
        level = max_levels
            .get(usize::try_from(rarity).ok()?)
            .and_then(|row| row.get(1))
            .copied()
            .unwrap_or(1);
    }
    let mut candidate = json!({
        "instId": index.to_string(),
        "type": "ASSIST",
        "population": base_hope(theme, rarity, false),
        "isUpgrade": false,
        "charId": char_id,
        "evolvePhase": evolve_phase,
        "level": level,
        "exp": 0,
        "favorPoint": source.get("favorPoint").map(value_round_i64).unwrap_or(0),
        "potentialRank": source.get("potentialRank").and_then(Value::as_i64).unwrap_or(0),
        "mainSkillLvl": source.get("mainSkillLvl").and_then(Value::as_i64).unwrap_or(1),
        "skills": source.get("skills").cloned().unwrap_or_else(|| json!([])),
        "defaultSkillIndex": 0,
        "skin": source.get("skinId").cloned().unwrap_or(Value::Null),
        "upgradeLimited": source_evolve == 2,
        "upgradePhase": 0,
        "charBuff": [],
        "isCure": false,
        "troopInstId": "0",
    });
    if let Some(object) = candidate.as_object_mut() {
        for field in ["currentEquip", "equip", "currentTmpl", "tmpl"] {
            if let Some(value) = source.get(field).filter(|value| !value.is_null()) {
                object.insert(field.to_string(), value.clone());
            }
        }
    }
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
            .filter(|source| source["charId"] == assist_char_id && source["evolvePhase"] == 2)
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
            .filter(|source| source["charId"] == assist_char_id && source["evolvePhase"] == 2)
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
        object.insert("instId".into(), json!(troop_index.to_string()));
    }
    troop_chars.insert(troop_index.to_string(), troop_char);
    troop["chars"] = Value::Object(troop_chars);

    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    ticket["assistList"] = json!({});
    ticket["starFriendAssistList"] = json!({});
    record_recruit(state, &current, &ticket, &result, cost)?;
    let upgrade = result["isUpgrade"].as_bool() == Some(true);
    ticket["result"] = result.clone();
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
