//! 助战候选快照与选中助战后的入队结算。

use super::*;

fn ticket_allows_assist(current: &Value, ticket: &Value) -> bool {
    current
        .get("player")
        .and_then(|player| player.get("state"))
        .and_then(Value::as_str)
        == Some("INIT")
        && ticket.get("needAssist").and_then(Value::as_bool) == Some(true)
        && (!matches!(current.pointer("/game/theme").and_then(Value::as_str), Some("rogue_1" | "rogue_6"))
            || ticket["index"]
                .as_str()
                .is_some_and(|id| blackstream_initial_ticket_ready(current, id)))
}

/// 按职业冻结两类助战，后续招募只消费已下发的候选。
pub fn get_ticket_assist_list(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
    profession: &str,
    profiles: &[Value],
) -> Result<(), RuleError> {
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
    let Some(info) = recruit_ticket_info(&detail, &ticket_id) else {
        return Ok(());
    };
    if !ticket_allows_profession(&info, profession) {
        return Ok(());
    }
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
    let Some(mut ticket) = current
        .get("inventory")
        .and_then(|value| value.get("recruit"))
        .and_then(|value| value.get(ticket_index))
        .cloned()
    else {
        return Ok(());
    };
    if ticket.get("state").and_then(Value::as_i64) != Some(1)
        || !ticket_allows_assist(&current, &ticket)
    {
        return Ok(());
    }

    let max_levels = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .unwrap_or_default();
    let band_effects = band_recruit_effect(state, pkg, &current);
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
        let Some(uid) = orig.get("uid").and_then(Value::as_str) else {
            continue;
        };
        let list = if orig["isStarFriend"].as_bool() == Some(true) {
            &mut stars
        } else {
            &mut normal
        };
        let Some(slots) = orig["assistCharList"].as_array() else {
            continue;
        };
        for (slot, source) in slots.iter().enumerate() {
            if list.len() >= limit {
                break;
            }
            let Some(char_id) = source["charId"].as_str() else {
                continue;
            };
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
                let Some(mask) = profession_id(profession).map(|id| 1_i64 << id) else { continue; };
                let Some(form) = amiya_ticket_form(source, base_matches, &alternative_professions, |value| value & mask != 0)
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
                .and_then(|row| row.i64("Rarity"));
            if theme == "rogue_6"
                && !rarity.is_some_and(|rarity| ticket_allows_rarity(&info, rarity))
            {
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
                    + if new_pricing { crate::rlv2::sarkaz_mechanics::tinman_recruit_hope_delta(&theme, source) } else { 0 };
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
                if effects.direct_upgrade && source["evolvePhase"].as_i64() == Some(2) {
                    project_direct_upgrade(source, &mut recruit);
                    if effects.limited_direct_upgrade {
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
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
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
    let char_id = source.get("charId").and_then(Value::as_str)?;
    let character = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let rarity = character.i64("Rarity").unwrap_or(-1);
    let source_evolve = source
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.get("level").and_then(Value::as_i64).unwrap_or(1);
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

/// 仅从 getTicketAssistList 已落盘的快照中消费助战选择。
pub fn recruit_assist_char(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    ticket_index: &str,
    profession: &str,
    assist_uid: &str,
    assist_char_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    let mut candidate = state.fork();
    let outcome = recruit_assist_char_inner(
        &mut candidate,
        pkg,
        now,
        ticket_index,
        profession,
        assist_uid,
        assist_char_id,
    )?;
    if outcome.changed {
        crate::rlv2::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
        *state = candidate;
    }
    Ok(outcome)
}

fn recruit_assist_char_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    ticket_index: &str,
    profession: &str,
    assist_uid: &str,
    assist_char_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut ticket) = recruit.get(ticket_index).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    if ticket.get("state").and_then(Value::as_i64) == Some(2) {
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
    if ticket.get("state").and_then(Value::as_i64) != Some(1) {
        return Ok(RecruitOutcome::empty());
    }
    if !ticket_allows_assist(&current, &ticket) {
        return Ok(RecruitOutcome::empty());
    }
    let ticket_id = ticket.get("id").and_then(Value::as_str).unwrap_or_default();
    let Some(info) = recruit_ticket_info(&detail, ticket_id) else {
        return Ok(RecruitOutcome::empty());
    };
    if !ticket_allows_profession(&info, profession) {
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
    let Some(mut result) = cached.get("recruit").cloned() else {
        return Ok(RecruitOutcome::empty());
    };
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
        || (theme == "rogue_6"
            && !pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, assist_char_id)
                .and_then(|row| row.i64("Rarity"))
                .is_some_and(|rarity| ticket_allows_rarity(&info, rarity)))
    {
        return Ok(RecruitOutcome::empty());
    }
    let candle = mark_candle_ticket(&mut result, pkg, &theme, ticket_id);
    result["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg));
    crate::rlv2::training_effects::project_char(state, &theme, assist_char_id, &mut result);
    project_capped_skills(pkg, &mut result);
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let cost = result
        .get("population")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    add_recruit_population(&mut player, cost)?;

    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let mut troop_chars = troop
        .get("chars")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let troop_index = next_troop_inst(state, &troop_chars)?;
    if result["upgradeLimited"] == true {
        let orig = &cached["orig"];
        let source = orig["assistSlotIndex"].as_u64()
            .and_then(|slot| orig["assistCharList"].get(slot as usize))
            .filter(|source| source["charId"] == assist_char_id && source["evolvePhase"] == 2)
            .ok_or_else(|| RuleError::internal("助战进阶快照缺失"))?;
        let mut upgrade = source.clone();
        upgrade["skin"] = result["skin"].clone();
        upgrade["favorPoint"] = result["favorPoint"].clone();
        upgrade["exp"] = json!(0);
        crate::ext::ext_set(state, &["rlv2", "run", "assistUpgrade", &troop_index.to_string()], upgrade)?;
    }
    let mut pushes = Vec::new();
    if current["game"]["theme"].as_str() == Some("rogue_6") {
        current["inventory"] = inventory;
        let upgrade = result["isUpgrade"].as_bool() == Some(true);
        crate::rlv2::blackstream_relics::bind_recruit(
            pkg,
            &mut current,
            ticket["id"].as_str().unwrap_or_default(),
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
    if theme == "rogue_2" && !upgrade {
        run_counter_add(state, &["recruits"], 1);
    }
    if theme == "rogue_6" && ticket["from"].as_str() != Some("initial") {
        run_counter_add(state, &["recruits"], 1);
    }
    recruit.insert(ticket_index.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    current["troop"] = troop;
    let module_before = current["module"].clone();
    if theme == "rogue_1" {
        crate::rlv2::phantom_opening::recruit(
            state,
            pkg,
            &mut player,
            assist_char_id,
            cost,
            false,
            true,
            false,
        );
    }
    if !upgrade {
        crate::rlv2::caerula_modes::recruit(pkg, &current, &mut player, assist_char_id);
    }
    if theme == "rogue_2" {
        crate::rlv2::caerula_commission::recruited(&mut player, upgrade);
        if upgrade {
            run_counter_add(state, &["caerulaUpgrades"], 1);
        }
        crate::rlv2::caerula_archive::record_roster(state, pkg, &current["troop"]["chars"])?;
    }
    crate::rlv2::training_effects::after_recruit(state, pkg, &mut current, &mut player, &result, now, &mut pushes)?;
    if current["module"] != module_before {
        state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    }

    remove_recruit_pending(&mut player, ticket_index);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    crate::rlv2::sarkaz_mechanics::refresh_troop(state, pkg)?;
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
