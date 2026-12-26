//! Recruit ticket activation and stashed tickets.

pub(in crate::rlv2) mod activation {
    use dtnext_rules_core::some_or;
    use crate::rlv2::recruit::*;

    fn candle_hope_discount(detail: &Record<'_>, current: &Value) -> i64 {
        let game = &current["game"];
        let mode = game["mode"].str_or_empty();
        let grade = game["modeGrade"].i64_or_zero();
        common::mode_grades(detail, mode)
            .filter(|(id, _)| *id <= grade)
            .filter_map(|(id, row)| {
                let (_, tail) = row.str("RuleDesc")?.split_once("燃烛时招募及进阶干员减少希望变为")?;
                let end = tail.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(tail.len());
                let discount = tail[..end].parse::<i64>().ok()?;
                Some((id, discount))
            })
            .max_by_key(|&(grade, _)| grade)
            .map_or(2, |(_, discount)| discount)
    }

    pub(in crate::rlv2) fn native_ticket_direct_upgrade(detail: &Record<'_>, theme: &str, id: &str) -> bool {
        let prefix = format!("{theme}_recruit_ticket_");
        let Some(code) = id.strip_prefix(&prefix) else { return false };
        let base = code.strip_suffix("_candle").unwrap_or(code);
        let Some(block) = base.strip_suffix("_vip") else { return false };
        let group = match (theme, block.strip_prefix("double_"), block.strip_prefix("5star_double_")) {
            ("rogue_4" | "rogue_5" | "rogue_6", Some(group), _) | ("rogue_6", _, Some(group)) => group,
            _ => return false,
        };
        if !matches!(group, "1" | "2" | "3" | "4") { return false; }
        if base != code && detail.dict_record("StashableTickets", &format!("{prefix}{base}"))
            .and_then(|ticket| ticket.str("StashedTicketId")) != Some(id)
        {
            return false;
        }
        let Some(item) = detail.dict_record("Items", id) else { return false };
        content::item_type_name(&item) == Some("RECRUIT_TICKET")
            && detail.dict_record("RecruitTickets", id).is_some_and(|row| {
                row.str("Id") == Some(id) && row.list("ProfessionList").is_some_and(|jobs| jobs.len() == 2)
            })
            && item.str("Usage")
                .is_some_and(|usage| usage.ends_with("，所有干员招募时直接就是直升的状态"))
    }

    pub fn active_recruit_ticket(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> RuleResult<bool> {
        change_ticket(state, |state, current| {
            activate_and_save(state, pkg, now, id, current)
        })
    }

    pub(in crate::rlv2) fn activate_and_save(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
        current: &mut Value,
    ) -> RuleResult<bool> {
        if !activate_recruit_ticket_in_current(state, pkg, now, id, current)? {
            return Ok(false);
        }
        state.save_part("player", current["player"].take())?;
        state.save_part("inventory", current["inventory"].take())?;
        Ok(true)
    }

    fn open_ticket(current: &mut Value, id: &str, choices: Vec<Value>) {
        let ticket = &mut current["inventory"]["recruit"][id];
        ticket["state"] = json!(1);
        ticket["list"] = Value::Array(choices);
        ticket["result"] = Value::Null;
    }

    pub(in crate::rlv2) fn activate_recruit_ticket_in_current(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
        current: &mut Value,
    ) -> RuleResult<bool> {
        let theme = ticket_theme(current)?.to_owned();
        let detail = common::theme_detail(pkg, &theme)?;
        let ticket = some_or!(current["inventory"]["recruit"].get(id), return Ok(false));
        let ticket_state = ticket["state"].as_i64().or_internal("招募券状态缺失或无效")?;
        let initial = ticket["from"].as_str() == Some("initial");
        let rules=policy::require(&theme)?.recruit;
        if rules.wait_for_initial_group && initial && !rogue_6_initial_ticket_ready(current,id) {
            return Ok(false);
        }
        if ticket_state == 1 {
            return ensure_recruit_pending(state, &mut current["player"], id);
        }
        if ticket_state != 0 {
            return Ok(false);
        }
        let ticket_id = ticket["id"].as_str().or_internal("招募券编号缺失")?;
        if let Some(special)=rules.special_ticket(&detail, Some(ticket_id)) {
            let choices=(special.candidates)(current);
            open_ticket(current,id,choices);
            if special.add_pending {ensure_recruit_pending(state,&mut current["player"],id)?;}
            return Ok(true);
        }
        let (info, upgrade_only) = some_or!(ticket_definition(&detail, ticket_id), return Ok(false));
        let rarities = some_or!(info.list("RarityList"), return Ok(false));
        let professions = ticket_professions(pkg, &info);
        if professions.is_empty() {
            return Ok(false);
        }
        let max_levels = pkg
            .root(GAME_DATA_TABLE)
            .and_then(|record| record.int_lists("MaxLevel"))
            .or_internal("干员等级上限配置缺失")?;
        let mut rows: Vec<(i64, Value)> = Vec::new();
        let mut once_slots_by_option = BTreeMap::new();
        let mut limited_direct_options = Vec::new();
        let tactical_upgrades = crate::rlv2::recruit_effects::rogue_2_tactical_upgrades(state, pkg, current)?;
        let effects = band_recruit_effect(state, pkg, current);
        let mut owned = std::collections::BTreeMap::new();

        // Native candle tickets also come directly from encounters. The special
        // free candle-only action already returned above and does not quote hope.
        let candle_discount = if crate::rlv2::training::candle_buff_for_ticket(pkg, &theme, ticket_id).is_some() {
            candle_hope_discount(&detail, current)
        } else {
            0
        };
        let temporary = ticket_id.contains("_recruit_ticket_temp_");
        let run_seed=rules.run_seed.map_or(now,|seed|seed(state,current));
        let free = info.list("ExtraFreeRarity").and_then(|list| list.i64(0));
        let guaranteed = if temporary {
            rarities.i64(0)
        } else if free.is_some() {
            free
        } else if let Some((_,rarity))=rules.forced_starting_ticket.filter(|(id,_)|initial && *id==ticket_id) {
            Some(rarity)
        } else if let Some(rarity) = initial::marked_starting_rarity(&detail, current, ticket) {
            Some(rarity)
        } else if rules.qualified_temporary.is_some_and(|test|test(current,initial,ticket_id)) {
            Some(3)
        } else {
            None
        };
        let ticket_direct = !upgrade_only && native_ticket_direct_upgrade(&detail, &theme, ticket_id);
        let direct_temporary = ticket_direct
            || (temporary && ticket_id.strip_suffix("_candle").unwrap_or(ticket_id).ends_with("_up"));
        let mut temporary_chars = Vec::new();
        if !upgrade_only {
            let elite_count = info.require_i64("ExtraEliteNum")?;
            if let Some(rarity) = guaranteed {
                let picked = temporary_recruit_char(
                    pkg, current, rarity, &professions, seed(run_seed, &theme, &format!("recruit-temp|{id}")),
                );
                if let Some(char_id) = picked {
                    temporary_chars.push((char_id, rarity, "FREE"));
                } else if temporary {
                    return Err(RuleError::bad_request("没有符合条件的临时干员"));
                }
            } else if elite_count == 0 {
                let mut candidates=rules.artifice_rarities.filter(|_|!initial).map_or_else(BTreeSet::new,|pick|pick(pkg,current));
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
                        temporary_recruit_char(pkg, current, rarity, &professions, roll)
                            .map(|char_id| (char_id, rarity, "FREE"))
                    })
                    .collect();
                let mut rng = SeededRng::new(seed(run_seed, &theme, &format!("extra-rarity|{id}")));
                if let Some(candidate) = pool.get(rng_below(&mut rng, pool.len())) {
                    temporary_chars.push(candidate.clone());
                }
            }
            let elite_count = elite_count.max(0) as usize;
            if elite_count > 0 {
                let pool = temporary_pool(pkg, current, &professions, None);
                for char_id in pick_n(seed(run_seed, &theme, &format!("elite|{id}")), &pool, elite_count) {
                    if let Some(rarity) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)
                        .and_then(|row| dtnext_rules_core::character::character_rarity(&row))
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
            for (inst, member) in current["troop"]["chars"].object_entries() {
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
            if rules.monthly_troop && current["game"]["mode"].as_str()==Some("MONTH_TEAM") {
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
                let char_id = some_or!(source.field_str("charId"), continue);
                if temporary_chars.iter().any(|(id, _, _)| id == char_id) {
                    continue;
                }
                let data = some_or!(pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id), continue);
                let rarity = some_or!(dtnext_rules_core::character::character_rarity(&data), continue);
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
                let base_matches = dtnext_rules_core::character::record_profession(pkg, &data)
                    .is_some_and(|role| professions.contains(&role));
                let source = if revision >= 3 && char_id == AMIYA {
                    let Some(form) = amiya_ticket_form(&source, base_matches, &alternative_professions, &professions)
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
                            current,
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
                                + rules.challenge_upgrade_cost.map_or(0,|cost|cost(current,true));
                        let cost =
                            crate::rlv2::training_effects::hope_cost(state, pkg, &theme, char_id, base, true);
                        let mut result = build_recruit_candidate(
                            &source,
                            rows.len(),
                            rarity,
                            cost.saturating_sub(candle_discount).max(0),
                            &max_levels,
                        ).or_internal("干员精一等级上限缺失")?;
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
                        result["type"] = if rules.monthly_troop && existing["type"].as_str()==Some("MONTHLY") {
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
                    current,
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
                    + if new_pricing { rules.operator_discount.map_or(0,|delta|delta(&theme,&source)) } else { 0 };
                let base = base
                    + effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false)
                    + recruit_effects.cost_delta
                    + difficulty_hope_delta(pkg, current, rarity, initial);
                let population =
                    crate::rlv2::training_effects::hope_cost(state, pkg, &theme, char_id, base, false);
                let mut result = build_recruit_candidate(
                    &source,
                    index,
                    rarity,
                    population.saturating_sub(candle_discount).max(0),
                    &max_levels,
                ).or_internal("干员精一等级上限缺失")?;
                crate::rlv2::training_effects::project_char(state, &theme, char_id, &mut result);
                let tactical_upgrade = source["evolvePhase"].as_i64() == Some(2)
                    && result["upgradeLimited"].as_bool() == Some(true)
                    && tactical_upgrades.contains(char_id);
                let direct_from_ticket = ticket_direct && source["evolvePhase"].as_i64() == Some(2);
                if recruit_effects.direct_upgrade || tactical_upgrade || direct_from_ticket {
                    project_direct_upgrade(&source, &mut result);
                }
                if direct_from_ticket {
                    result["type"] = json!("UPGRADE_BONUS");
                }
                if recruit_effects.limited_direct_upgrade && !(tactical_upgrade || direct_from_ticket) {
                    limited_direct_options.push(index.to_string());
                }
                if rules.prepare_direct.is_some() {
                    owned.insert(char_id.to_owned(), source);
                }
                rows.push((rarity, result));
            }
        }
        for (char_id, temp_rarity, kind) in temporary_chars {
            let mut candidate = temporary_recruit_candidate(
                pkg,
                &theme,
                &char_id,
                rows.len(),
                temp_rarity,
                direct_temporary,
                &max_levels,
            )
                .or_internal("临时招募干员养成数据缺失")?;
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
                    .and_then(|row| dtnext_rules_core::character::character_rarity(&row))
                else {
                    continue;
                };
                let source = some_or!(crate::rlv2::mercenary::character(pkg, char_id, 0), continue);
                let mut candidate =
                    build_recruit_candidate(&source, rows.len(), rarity, 0, &max_levels).or_internal("干员精一等级上限缺失")?;
                candidate["type"] = json!("THIRD_LOW");
                candidate["favorPoint"] = json!(dtnext_rules_core::character::load_max_favor(pkg).or_internal("内容包缺少干员信赖上限")?);
                candidate["mainSkillLvl"] = json!(7);
                candidate["upgradeLimited"] = json!(false);
                crate::rlv2::training_effects::project_char(state, &theme, char_id, &mut candidate);
                rows.push((rarity, candidate));
            }
        }
        let list: Vec<Value> = rows
            .into_iter()
            .map(|(_, mut value)| {
                if value["type"].as_str() != Some("UPGRADE_BONUS") {
                    if let Some(source) = value["charId"].as_str().and_then(|id| owned.get(id)) {
                        effects.project_direct_recruit(pkg, source, &mut value);
                    }
                }
                mark_candle_ticket(&mut value, pkg, &theme, ticket_id);
                project_capped_skills(pkg, &mut value);
                value
            })
            .collect();
        open_ticket(current, id, list);
        ensure_recruit_pending(state, &mut current["player"], id)?;
        save_ticket_recruit_effects(
            state,
            id,
            &once_slots_by_option,
            &limited_direct_options,
            None,
        )?;
        Ok(true)
    }

    /// 补齐已有战后招募待办里尚未冻结的候选，沿用原发券时间。
    pub fn repair_pending_reward_tickets(
        state: &PlayerState,
        pkg: &Package,
        current: &mut Value,
    ) -> RuleResult<Option<Value>> {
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
}

pub(in crate::rlv2) mod stash {
    use dtnext_rules_core::some_or;
    use crate::rlv2::recruit::*;

    fn stash_recruit_pool(detail: &Record<'_>, theme: &str, pool_id: &str) -> Vec<String> {
        let prefix = format!("{theme}_recruit_ticket_");
        let special_only = matches!(pool_id, "pool_recruit_band_23_2" | "pool_recruit_spband");
        let mut pool = detail.records("StashableTickets")
            .filter_map(|entry| entry.str("Key"))
            .filter(|id| id.starts_with(&prefix))
            .filter(|id| !special_only || id.ends_with("_sp"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        pool.sort();
        pool
    }

    pub(in crate::rlv2) fn reward_stashed_recruit_on_floor(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        current: &mut Value,
        zone: i64,
        now: i64,
    ) -> RuleResult<bool> {
        let theme = some_or!(current["game"]["theme"].as_str(), return Ok(false));
        if theme != "rogue_5" {
            return Ok(false);
        }
        let inventory = &current["inventory"];
        if inventory.field_object("relic").is_none() {
            return Ok(false);
        }
        let limit = crate::rlv2::training_effects::stash_limit(detail, inventory, 0)?.max(0) as usize;
        let mut stash = inventory.field_array("stashRecruit")
            .cloned()
            .unwrap_or_default();
        if stash.len() >= limit {
            return Ok(false);
        }
        let pool_config = active_pool_config(state, theme)?;
        let mut changed = false;
        for (slot, buffs) in active_relic_buffs(pkg, current, theme) {
            for (buff_index, buff) in buffs.iter().enumerate() {
                if buff.key != "zone_into_reward_stash_recruit" {
                    continue;
                }
                let pool_id = some_or!(buff.text("id"), continue);
                let pool = stash_recruit_pool(detail, theme, &pool_id);
                let count = buff
                    .num("count")
                    .map(|count| {
                        if count.is_finite() {
                            (count.max(0.0) as usize).min(15)
                        } else {
                            0
                        }
                    })
                    .unwrap_or(1);
                for draw in 0..count {
                    if stash.len() >= limit {
                        break;
                    }
                    let Some(ticket_id) = pick_pool_n(
                        seed(
                            now,
                            theme,
                            &format!("floor-stash|{zone}|{slot}|{buff_index}|{draw}"),
                        ),
                        &pool,
                        1,
                        pool_config.as_ref(),
                        PoolKind::RecruitTicket,
                    )
                    .into_iter()
                    .next() else {
                        break;
                    };
                    let stashed_id = some_or!(stashed_ticket_id(detail, &ticket_id)?, continue);
                    stash.push(json!(stashed_id));
                    changed = true;
                }
            }
        }
        if changed {
            current["inventory"]["stashRecruit"] = Value::Array(stash);
        }
        Ok(changed)
    }

    fn stashed_ticket_id<'a>(detail: &Record<'a>, ticket_id: &str) -> RuleResult<Option<&'a str>> {
        let Some(entry) = detail.list("StashableTickets")
            .and_then(|rows| rows.find_by_str("Key", ticket_id))
        else {
            return Ok(None);
        };
        let id = entry.table("Value").and_then(|value| value.str("StashedTicketId"))
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal(format!("缺少招募券 {ticket_id} 的暂存映射")))?;
        Ok(Some(id))
    }

    pub(in crate::rlv2) fn stashed_ticket_count(current: &Value) -> usize {
        current["inventory"]["stashRecruit"].as_array()
            .map_or(0, Vec::len)
    }

    pub fn stash_recruit_ticket(
        state: &mut PlayerState,
        pkg: &Package,
        ticket_index: &str,
    ) -> RuleResult<bool> {
        change_ticket(state, |state, current| {
            let theme = ticket_theme(current)?;
            let detail = common::theme_detail(pkg, theme)?;
            let inventory = &current["inventory"];
            let ticket = some_or!(inventory["recruit"].get(ticket_index), return Ok(false));
            let status = ticket["state"].as_i64().or_internal("招募券状态缺失或无效")?;
            if status >= 2 || matches!(ticket["from"].as_str(), Some("initial" | "stash")) {
                return Ok(false);
            }
            let id = ticket["id"].as_str().or_internal("招募券编号缺失")?;
            let stashed_id = some_or!(stashed_ticket_id(&detail, id)?, return Ok(false));
            let limit = if matches!(theme, "rogue_5" | "rogue_6") {
                crate::rlv2::training_effects::stash_limit(&detail, inventory, 0)?
            } else {
                detail.table("GameConst").or_internal("缺少探索常量")?
                    .require_i64("RecruitStashMaxNum")?
            };
            if stashed_ticket_count(current) >= limit.max(0) as usize {
                return Ok(false);
            }
            let stash = &mut current["inventory"]["stashRecruit"];
            match stash {
                Value::Null => *stash = json!([stashed_id]),
                Value::Array(items) => items.push(json!(stashed_id)),
                _ => return Err(RuleError::internal("暂存招募券列表无效")),
            }
            retire_ticket(state, current, ticket_index)?;
            Ok(true)
        })
    }

    pub fn use_stashed_ticket(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> RuleResult<bool> {
        change_ticket(state, |state, current| {
            let theme = ticket_theme(current)?;
            let detail = common::theme_detail(pkg, theme)?;
            let needs_event = matches!(theme, "rogue_5" | "rogue_6");
            let mut player = current["player"].take();
            let pending = if needs_event {
                let events = some_or!(player["pending"].as_array_mut(), return Ok(false));
                if events.first().is_none_or(|event| event["type"] != "USE_STASHED_TICKET") {
                    return Ok(false);
                }
                if id.is_empty() {
                    events.remove(0);
                    let next = if events.is_empty() { "WAIT_MOVE" } else { "PENDING" };
                    player["state"] = json!(next);
                    state.save_part("player", player)?;
                    return Ok(true);
                }
                let count = events[0]["content"]["useStashedTicket"]["count"].as_i64()
                    .or_internal("暂存招募券使用次数缺失")?;
                if count <= 0 {
                    return Ok(false);
                }
                Some((events, count))
            } else {
                None
            };

            let original = current["inventory"]["recruit"][id]["id"].as_str().map(str::to_owned);
            let Some(stash) = current.pointer_mut("/inventory/stashRecruit").and_then(Value::as_array_mut) else {
                return Ok(false);
            };
            let position = |key: &str| stash.iter().position(|ticket| ticket.as_str() == Some(key));
            let (stored_id, index) = if let Some(index) = position(id) {
                (id, index)
            } else {
                let Some(original) = original else { return Ok(false) };
                let Some(mapped) = stashed_ticket_id(&detail, &original)? else { return Ok(false) };
                let Some(index) = position(mapped) else { return Ok(false) };
                (mapped, index)
            };
            stash.remove(index);
            if let Some((events, count)) = pending {
                if count == 1 || stash.is_empty() {
                    events.remove(0);
                } else {
                    events[0]["content"]["useStashedTicket"]["count"] = json!(count - 1);
                }
                // 旧存档可能从待办队列推导下一事件编号，先反映本次用券。
                state.save_part("player", &player)?;
            }
            current["player"] = player;
            let index = add_recruit_ticket_entry(current, stored_id, now, TicketSource::Stash)?;
            activation::activate_and_save(state, pkg, now, &index, current)
        })
    }
}
