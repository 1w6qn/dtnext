//! 激活招募券并冻结候选，补齐未生成候选的战后待办。

use super::*;

pub fn active_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = active_recruit_ticket_inner(&mut candidate, pkg, now, id)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn active_recruit_ticket_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let mut current = common::require_current(state)?;
    let changed = activate_recruit_ticket_in_current(state, pkg, now, id, &mut current)?;
    if changed {
        state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].take())?;
    }
    Ok(changed)
}

pub(super) fn activate_recruit_ticket_in_current(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    current: &mut Value,
) -> Result<bool, RuleError> {
    let Some(theme) = current["game"]["theme"]
        .as_str()
        .filter(|theme| !theme.is_empty())
        .map(str::to_owned)
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let detail = common::theme_detail(pkg, &theme)?;
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(id).cloned() else {
        return Ok(false);
    };
    let ticket_state = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    let initial = ticket["from"].as_str() == Some("initial");
    if matches!(theme.as_str(), "rogue_1" | "rogue_6") && initial && !blackstream_initial_ticket_ready(&current, id) {
        return Ok(false);
    }
    if ticket_state == 1 {
        return ensure_recruit_pending(state, &mut current["player"], id);
    }
    if ticket_state != 0 {
        return Ok(false);
    }
    let ticket_id = ticket
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if theme == "rogue_2" && ticket_id == "rogue_2_custom_ticket_purify" {
        ticket["state"] = json!(1);
        ticket["list"] = json!(crate::rlv2::caerula_combat::purify_candidates(&current));
        ticket["result"] = Value::Null;
        current["inventory"]["recruit"][id] = ticket;
        ensure_recruit_pending(state, &mut current["player"], id)?;
        return Ok(true);
    }
    if theme == "rogue_5" && ticket_id == crate::rlv2::jiyuan_mechanics::BORROW_TICKET {
        let choices = crate::rlv2::jiyuan_mechanics::candle_candidates(&current);
        ticket["state"] = json!(1);
        ticket["list"] = json!(choices);
        ticket["result"] = Value::Null;
        current["inventory"]["recruit"][id] = ticket;
        return Ok(true);
    }
    let Some((info, upgrade_only)) = ticket_definition(&detail, &ticket_id) else {
        return Ok(false);
    };
    let Some(professions) = info.list("ProfessionList") else {
        return Ok(false);
    };
    if professions.is_empty() {
        return Ok(false);
    }
    let Some(rarities) = info.list("RarityList") else {
        return Ok(false);
    };
    let professions = profession_mask(&professions);
    if professions == 0 {
        return Ok(false);
    }
    let max_levels = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .unwrap_or_default();
    let mut rows: Vec<(i64, Value)> = Vec::new();
    let mut once_slots_by_option = BTreeMap::new();
    let mut limited_direct_options = Vec::new();
    let tactical_upgrades = crate::rlv2::recruit_effects::caerula_tactical_upgrades(state, pkg, &current)?;
    let effects = band_recruit_effect(state, pkg, &current);
    let mut owned = std::collections::BTreeMap::new();

    let candle_discount = if theme == "rogue_5" && ticket["from"].as_str() == Some("stash") {
        2
    } else {
        0
    };
    let temporary = ticket_id.contains("_recruit_ticket_temp_");
    let run_seed = if theme == "rogue_6" {
        crate::rlv2::blackstream_opening::run_seed(state, &current) as i64
    } else {
        now
    };
    let free = info.list("ExtraFreeRarity").and_then(|list| list.i64(0));
    let guaranteed = if temporary {
        rarities.i64(0)
    } else if free.is_some() {
        free
    } else if theme == "rogue_6" && initial && ticket_id == RL06_RANDOM_TICKET {
        Some(4)
    } else if crate::rlv2::sarkaz_challenge::guaranteed_temporary(&current, initial, &ticket_id) {
        Some(3)
    } else {
        None
    };
    let direct_temporary = temporary && ticket_id.strip_suffix("_candle").unwrap_or(&ticket_id).ends_with("_up");
    let mut temporary_chars = Vec::new();
    if !upgrade_only {
        if let Some(rarity) = guaranteed {
            let picked = temporary_recruit_char(
                pkg, current, rarity, professions, seed(run_seed, &theme, &format!("recruit-temp|{id}")),
            );
            if let Some(char_id) = picked {
                temporary_chars.push((char_id, rarity, "FREE"));
            } else if temporary {
                return Err(RuleError::bad_request("没有符合条件的临时干员"));
            }
        } else if info.i64("ExtraEliteNum").unwrap_or(0) == 0 {
            let mut candidates = if !initial && theme == "rogue_3" {
                crate::rlv2::sami_totem::temporary_recruit_rarities(pkg, current)
            } else {
                BTreeSet::new()
            };
            if candidates.is_empty() {
                let start = current["game"]["start"].as_i64().unwrap_or(run_seed);
                let mut rng = SeededRng::new(seed(start, &theme, &format!("temporary|{id}")));
                if rng_chance(&mut rng, temporary_chance(pkg, current, &theme)) {
                    candidates.extend(3..=5);
                }
            }
            let pool: Vec<_> = candidates.into_iter()
                .filter(|&rarity| list_contains_i64(&rarities, rarity))
                .filter_map(|rarity| {
                    let roll = seed(run_seed, &theme, &format!("extra-temp|{id}|{rarity}"));
                    temporary_recruit_char(pkg, current, rarity, professions, roll)
                        .map(|char_id| (char_id, rarity, "FREE"))
                })
                .collect();
            let mut rng = SeededRng::new(seed(run_seed, &theme, &format!("extra-rarity|{id}")));
            if let Some(candidate) = pool.get(rng_below(&mut rng, pool.len())) {
                temporary_chars.push(candidate.clone());
            }
        }
        let elite_count = info.i64("ExtraEliteNum").unwrap_or(0).max(0) as usize;
        if elite_count > 0 {
            let pool = temporary_pool(pkg, current, professions, None);
            for char_id in pick_n(seed(run_seed, &theme, &format!("elite|{id}")), &pool, elite_count) {
                if let Some(rarity) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)
                    .and_then(|row| row.i64("Rarity"))
                {
                    temporary_chars.push((char_id, rarity, "THIRD"));
                }
            }
        }
    }
    if !temporary {
        let mut chars = state.get(&["troop", "chars"])
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        // 助战和临时招募使用本次探索的养成数据，即使本人持有同名干员。
        for (inst, member) in current["troop"]["chars"].as_object().into_iter().flatten() {
            let Some(char_id) = member["charId"].as_str() else { continue };
            if !matches!(member["type"].as_str(), Some("ASSIST" | "FREE" | "THIRD" | "THIRD_LOW")) {
                continue;
            }
            chars.retain(|_, character| character["charId"] != char_id);
            if member["upgradeLimited"] != true {
                continue;
            }
            if let Some(source) = upgrade_source(state, pkg, member) {
                chars.insert(format!("guest:{inst}"), source);
            }
        }
        if theme == "rogue_2" && current["game"]["mode"].as_str() == Some("MONTH_TEAM") {
            if let Some(mapped) = current["troop"]["chars"].as_object().and_then(|troop| {
                troop.values().find(|member| member["type"].as_str() == Some("MONTHLY"))
            }) {
                chars.retain(|_, character| character["charId"] != mapped["charId"]);
                chars.insert("mapped".into(), mapped.clone());
            }
        }
        let mut entries: Vec<(i64, String, Value)> = chars
            .into_iter()
            .map(|(key, value)| (key.parse::<i64>().unwrap_or(i64::MAX), key, value))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        let revision = crate::rlv2::recruit_effects::hope_pricing_revision(state);
        for (_, _, source) in entries {
            let Some(char_id) = source.get("charId").and_then(Value::as_str) else {
                continue;
            };
            if temporary_chars.iter().any(|(id, _, _)| id == char_id) {
                continue;
            }
            let Some(data) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
                continue;
            };
            let profession = data.i64("Profession").unwrap_or(-1);
            let rarity = data.i64("Rarity").unwrap_or(-1);
            if !list_contains_i64(&rarities, rarity) {
                continue;
            }
            let new_pricing = revision >= 2;
            let best_profession_only = revision >= 3 && char_id == AMIYA;
            let alternative_professions = if new_pricing {
                crate::rlv2::recruit_effects::alternative_hope_professions(pkg, char_id, &source, Some(state))
            } else {
                Vec::new()
            };
            let base_matches = (profession & professions) != 0;
            let source = if revision >= 3 && char_id == AMIYA {
                let Some(form) = amiya_ticket_form(&source, base_matches, &alternative_professions, |value| value & professions != 0)
                    else { continue; };
                if source["currentTmpl"].as_str().unwrap_or(AMIYA) == form {
                    source
                } else {
                    let Some(adjusted) = project_amiya_ticket_form(pkg, &source, form) else { continue; };
                    adjusted
                }
            } else if base_matches {
                source
            } else {
                continue;
            };
            let Some(char_id) = source["charId"].as_str() else { continue; };
            if let Some((inst, existing)) =
                current["troop"]["chars"].as_object().and_then(|chars| {
                    chars.iter().find(|(_, ch)| {
                        ch["charId"].as_str() == Some(char_id)
                            && ch["type"].as_str() != Some(crate::rlv2::mercenary::STATE)
                    })
                })
            {
                if existing["upgradeLimited"].as_bool() == Some(true)
                    && source["evolvePhase"].as_i64() == Some(2)
                {
                    let base = if upgrade_only { 0 } else { base_hope(&theme, rarity, true) };
                    let recruit_effects = candidate_effects(
                        state,
                        pkg,
                        &current,
                        char_id,
                        &alternative_professions,
                        best_profession_only,
                        true,
                        now,
                        id,
                        &format!("upgrade:{char_id}"),
                    );
                    let base =
                        base + effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, true) + recruit_effects.cost_delta
                            + crate::rlv2::sarkaz_challenge::upgrade_hope(&current, true);
                    let cost =
                        crate::rlv2::training_effects::hope_cost(state, pkg, &theme, char_id, base, true);
                    let mut result = build_recruit_candidate(
                        &source,
                        rows.len(),
                        rarity,
                        cost.saturating_sub(candle_discount).max(0),
                        &max_levels,
                    );
                    for field in ["evolvePhase", "level", "exp"] {
                        result[field] = source[field].clone();
                    }
                    result["charBuff"] = existing["charBuff"]
                        .as_array()
                        .cloned()
                        .map(Value::Array)
                        .unwrap_or_else(|| json!([]));
                    result["upgradeLimited"] = json!(false);
                    result["upgradePhase"] = json!(1);
                    result["isUpgrade"] = json!(true);
                    result["troopInstId"] = json!(inst);
                    result["type"] = if theme == "rogue_2" && existing["type"].as_str() == Some("MONTHLY") {
                        json!("MONTHLY")
                    } else {
                        json!("UPGRADE")
                    };
                    crate::rlv2::training_effects::project_char(state, &theme, char_id, &mut result);
                    rows.push((rarity, result));
                }
                continue;
            }
            if upgrade_only {
                continue;
            }
            let index = rows.len();
            let recruit_effects = candidate_effects(
                state,
                pkg,
                &current,
                char_id,
                &alternative_professions,
                best_profession_only,
                false,
                now,
                id,
                &format!("operator:{char_id}"),
            );
            if !recruit_effects.recruit_cost_once_slots.is_empty() {
                once_slots_by_option.insert(
                    index.to_string(),
                    recruit_effects.recruit_cost_once_slots.clone(),
                );
            }
            let base = base_hope(&theme, rarity, false)
                + if new_pricing { crate::rlv2::sarkaz_mechanics::tinman_recruit_hope_delta(&theme, &source) } else { 0 };
            let base = base
                + effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false)
                + recruit_effects.cost_delta
                + difficulty_hope_delta(pkg, &current, rarity, initial);
            let population =
                crate::rlv2::training_effects::hope_cost(state, pkg, &theme, char_id, base, false);
            let mut result = build_recruit_candidate(
                &source,
                index,
                rarity,
                population.saturating_sub(candle_discount).max(0),
                &max_levels,
            );
            crate::rlv2::training_effects::project_char(state, &theme, char_id, &mut result);
            let tactical_upgrade = source["evolvePhase"].as_i64() == Some(2)
                && result["upgradeLimited"].as_bool() == Some(true)
                && tactical_upgrades.contains(char_id);
            if recruit_effects.direct_upgrade || tactical_upgrade {
                project_direct_upgrade(&source, &mut result);
            }
            if recruit_effects.limited_direct_upgrade && !tactical_upgrade {
                limited_direct_options.push(index.to_string());
            }
            if theme == "rogue_6" {
                owned.insert(char_id.to_owned(), source);
            }
            rows.push((rarity, result));
        }
    }
    for (char_id, temp_rarity, kind) in temporary_chars {
        let mut candidate = temporary_recruit_candidate(
            pkg,
            &char_id,
            rows.len(),
            temp_rarity,
            direct_temporary,
            &max_levels,
        )
            .ok_or_else(|| RuleError::internal("临时招募干员养成数据缺失"))?;
        candidate["type"] = json!(kind);
        crate::rlv2::training_effects::project_char(state, &theme, &char_id, &mut candidate);
        rows.push((temp_rarity, candidate));
    }
    if let Some(extras) = info.list("ExtraCharIds") {
        for char_id in dtnext_data::record::strings(Some(extras)) {
            if rows
                .iter()
                .any(|(_, candidate)| candidate["charId"].as_str() == Some(char_id))
            {
                continue;
            }
            let Some(rarity) = pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                .and_then(|row| row.i64("Rarity"))
            else {
                continue;
            };
            let Some(source) = crate::rlv2::mercenary::character(pkg, char_id, 0) else {
                continue;
            };
            let mut candidate =
                build_recruit_candidate(&source, rows.len(), rarity, 0, &max_levels);
            candidate["type"] = json!("THIRD_LOW");
            candidate["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg));
            candidate["mainSkillLvl"] = json!(7);
            candidate["upgradeLimited"] = json!(false);
            crate::rlv2::training_effects::project_char(state, &theme, char_id, &mut candidate);
            rows.push((rarity, candidate));
        }
    }
    let list: Vec<Value> = rows
        .into_iter()
        .map(|(_, mut value)| {
            if let Some(source) = value["charId"].as_str().and_then(|id| owned.get(id)) {
                effects.project_direct_recruit(pkg, source, &mut value);
            }
            mark_candle_ticket(&mut value, pkg, &theme, &ticket_id);
            project_capped_skills(pkg, &mut value);
            value
        })
        .collect();
    ticket["state"] = json!(1);
    ticket["list"] = Value::Array(list);
    ticket["result"] = json!(null);
    recruit.insert(id.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    ensure_recruit_pending(state, &mut current["player"], id)?;
    save_ticket_recruit_effects(
        state,
        id,
        &once_slots_by_option,
        &limited_direct_options,
        None,
    )?;
    current["inventory"] = inventory;
    Ok(true)
}

/// 补齐已有战后招募待办里尚未冻结的候选，沿用原发券时间。
pub fn repair_pending_reward_tickets(
    state: &PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> Result<Option<Value>, RuleError> {
    let tickets = common::pending_slice(&current["player"])
        .iter()
        .filter_map(pending_ticket_index)
        .filter_map(|id| {
            let ticket = &current["inventory"]["recruit"][id];
            if ticket["state"] == 0 && ticket["from"] == "battle" {
                Some((id.to_owned(), ticket["ts"].as_i64()?))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if tickets.is_empty() {
        return Ok(None);
    }
    let mut candidate = state.fork();
    let mut changed = false;
    for (id, now) in tickets {
        changed |= activate_recruit_ticket_in_current(&mut candidate, pkg, now, &id, current)?;
    }
    Ok(if changed { candidate.get(&["dnExt"]) } else { None })
}
