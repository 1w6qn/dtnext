use super::exploration::refresh_cursor_fog;
use super::*;

pub(super) fn gain_sami_totem(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let Some(totem) = current.pointer("/module/totem").filter(|totem| totem.is_object()) else {
        return Ok(());
    };
    let mut pieces = totem["totemPiece"].as_array().cloned().unwrap_or_default();
    let index = pieces.iter()
        .filter_map(|piece| piece["index"].as_str()?.strip_prefix("t_")?.parse::<usize>().ok())
        .max().unwrap_or(pieces.len()).saturating_add(1);
    let index = format!("t_{index}");
    let mut piece = json!({"id": id, "index": index, "used": false, "ts": now});
    super::sami_progress::mark_collected(state, pkg, "totem", id, now)?;
    if let Some(affix) = super::sami_chaos::totem_affix(current, pkg, &index) {
        super::sami_progress::mark_collected(state, pkg, "affix", &affix, now)?;
        piece["affix"] = json!(affix);
    }
    pieces.push(piece);
    current["module"]["totem"]["totemPiece"] = Value::Array(pieces);
    run_counter_add(state, &["samiTotem"], 1);
    Ok(())
}

pub(super) fn recruit_ticket_variant(
    pkg: &Package,
    current: &Value,
    theme: &str,
    ticket_id: &str,
    source: &str,
) -> String {
    if theme == "rogue_5" {
        for buff in super::jiyuan_copper::active_buffs(pkg, current) {
            if buff.key == "change_reward" && buff.text("from").as_deref() == Some(ticket_id)
                && buff.text("mask").is_none_or(|mask| mask.split(',').any(|part| part.trim() == source))
            {
                if let Some(id) = buff.text("to") {
                    return id;
                }
            }
        }
    }
    let mut relics: Vec<_> = current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.iter())
        .collect();
    relics.sort_by(|left, right| left.0.cmp(right.0));
    for (_, relic) in relics {
        if relic["used"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = relic["id"].as_str() else {
            continue;
        };
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        if let Some(variant) = buffs.into_iter().find_map(|buff| {
            if buff.key != "change_reward" || buff.text("from").as_deref() != Some(ticket_id) {
                return None;
            }
            let mask = buff.text("mask").unwrap_or_default();
            if !mask.is_empty() && !mask.split(',').map(str::trim).any(|entry| entry == source) {
                return None;
            }
            buff.text("to")
        }) {
            return variant;
        }
    }
    ticket_id.to_owned()
}

pub(super) fn append_recruit_ticket_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    theme: &str,
    now: i64,
    battle_id: &str,
    rewards: &mut Vec<Value>,
) -> Result<(), RuleError> {
    if theme == "rogue_6" {
        return Ok(());
    }
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
    let mut pool = super::recruit::battle_recruit_ticket_pool(detail, theme);
    if theme == super::sarkaz_mechanics::THEME {
        let current = super::sarkaz_mechanics::current(state)?;
        super::sarkaz_challenge::filter_tickets(&current, &mut pool);
    }
    if pool.is_empty() {
        return Ok(());
    }
    let pool_config = super::active_pool_config(state, theme)?;
    let ticket_group = rewards.iter().position(|group| {
        group["items"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&format!("{theme}_recruit_ticket_")))
            })
        })
    });
    let ticket_group = match ticket_group {
        Some(index) => index,
        None => {
            let Some(ticket) = pick_pool_n(
                seed(now, theme, &format!("battle-recruit|{battle_id}|base")),
                &pool,
                1,
                pool_config.as_ref(),
                PoolKind::RecruitTicket,
            )
            .pop() else {
                return Ok(());
            };
            let index = rewards.len();
            rewards.push(json!({
                "index": index,
                "items": [{"sub":0,"id":ticket,"count":1}],
                "done": 0,
            }));
            index
        }
    };
    if let Some(items) = rewards
        .get_mut(ticket_group)
        .and_then(|group| group.get_mut("items"))
        .and_then(Value::as_array_mut)
    {
        let preferred = match super::caerula_modes::investigation(&current) {
            Some(11) => Some("rogue_2_recruit_ticket_special"),
            Some(12) => Some("rogue_2_recruit_ticket_support"),
            _ => None,
        };
        if let Some(ticket) = preferred.filter(|id| {
            pool.iter().any(|item| item.as_str() == *id)
                && pool_config.as_ref().and_then(|config| config.weight(PoolKind::RecruitTicket, id)) != Some(0)
                && !items.iter().any(|item| item["id"].as_str() == Some(*id))
        }) {
            // 未知实际提高倍率，用战斗种子在一半胜场追加指定职业候选。
            let mut rng = SeededRng::new(seed(now, theme, &format!("investigation-ticket|{battle_id}")));
            if rng_chance(&mut rng, 0.5) {
                let sub = items.len();
                items.push(json!({"sub":sub,"id":ticket,"count":1}));
            }
        }
        for item in items {
            if let Some(ticket_id) = item["id"].as_str() {
                item["id"] = json!(recruit_ticket_variant(
                    pkg, &current, theme, ticket_id, "battle",
                ));
            }
        }
    }
    let mut extra_options = 0usize;
    let mut extra_tickets = 0usize;
    let mut relics: Vec<_> = current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.iter())
        .collect();
    relics.sort_by(|left, right| left.0.cmp(right.0));
    for (slot, relic) in relics {
        if relic["used"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = relic["id"].as_str() else {
            continue;
        };
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for (index, buff) in buffs.iter().enumerate() {
            match buff.key.as_str() {
                "battle_extra_recruit_ticket" => {
                    extra_options = extra_options.saturating_add(
                        buff.num("count")
                            .filter(|count| count.is_finite() && *count > 0.0)
                            .map(|count| count as usize)
                            .unwrap_or(0)
                            .min(8),
                    );
                }
                "battle_extra_recruit" => {
                    let probability = buff.num("up").unwrap_or(0.0).clamp(0.0, 1.0);
                    let mut buff_rng = SeededRng::new(seed(
                        now,
                        theme,
                        &format!("battle-extra-recruit|{battle_id}|{slot}|{index}"),
                    ));
                    if rng_chance(&mut buff_rng, probability) {
                        extra_tickets = extra_tickets.saturating_add(1);
                    }
                }
                _ => {}
            }
        }
    }
    if extra_options > 0 {
        let Some(items) = rewards
            .get_mut(ticket_group)
            .and_then(|group| group.get_mut("items"))
            .and_then(Value::as_array_mut)
        else {
            return Ok(());
        };
        let existing: Vec<_> = items
            .iter()
            .filter_map(|item| item["id"].as_str())
            .map(str::to_owned)
            .collect();
        let candidates: Vec<_> = pool
            .iter()
            .filter(|id| !existing.iter().any(|item| item == *id))
            .cloned()
            .collect();
        let additions = pick_pool_n(
            seed(
                now,
                theme,
                &format!("battle-recruit|{battle_id}|extra-options"),
            ),
            &candidates,
            extra_options,
            pool_config.as_ref(),
            PoolKind::RecruitTicket,
        );
        for id in additions {
            let id = recruit_ticket_variant(pkg, &current, theme, &id, "battle");
            if items
                .iter()
                .any(|item| item["id"].as_str() == Some(id.as_str()))
            {
                continue;
            }
            let sub = items.len();
            items.push(json!({"sub":sub,"id":id,"count":1}));
        }
    }
    for extra in 0..extra_tickets {
        let Some(ticket) = pick_pool_n(
            seed(
                now,
                theme,
                &format!("battle-extra-ticket|{battle_id}|{extra}"),
            ),
            &pool,
            1,
            pool_config.as_ref(),
            PoolKind::RecruitTicket,
        )
        .pop() else {
            break;
        };
        let ticket = recruit_ticket_variant(pkg, &current, theme, &ticket, "battle");
        let index = rewards.len();
        rewards.push(json!({
            "index": index,
            "items": [{"sub":0,"id":ticket,"count":1}],
            "done": 0,
        }));
    }
    Ok(())
}

/// 发放一件战斗奖励物品（官方分发表按 items[id].type 走，参考实现 inventory.ts:338-680）。
///
/// 已落地类型：GOLD/HP/HPMAX/POPULATION/EXP/SQUAD_CAPACITY/SHIELD/KEY_POINT/DICE_POINT/
/// RELIC/RECRUIT_TICKET/UPGRADE_TICKET/LOCKED_TREASURE/CAPSULE/BP_POINT；
/// 主题专用模块处理思绪、零件等局内物品。
pub(super) fn grant_reward_item(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    theme: &str,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    item: &Value,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut pushes = Vec::new();
    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
    let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
    let count = if theme == "rogue_5" {
        super::jiyuan_copper::gain_count(pkg, current, id, count)
    } else {
        count
    };
    let actual = item.get("_actual_id").and_then(Value::as_str);
    let kind = roguelike_item_type(pkg, detail, id).unwrap_or_else(|| "NONE".to_string());
    if player["state"].as_str() != Some("INIT") {
        super::caerula_modes::progress(pkg, current, player, "ITEM_GET", &kind, count);
        super::caerula_modes::progress(pkg, current, player, "ITEM_COST", &kind, count.saturating_neg());
    }
    let phantom_exploring = theme == "rogue_1" && player["state"] != "INIT";
    match kind.as_str() {
        "GOLD" => {
            if theme == "rogue_3" {
                super::sami_modes::grant_gold(state, player, count);
            } else {
                add_property_i64(player, "gold", count);
            }
            if phantom_exploring && count > 0 {
                run_counter_add(state, &["goldGained"], count);
            }
            if theme == super::sarkaz_mechanics::THEME && count > 0 {
                run_counter_add(state, &["sarkaz", "goldGained"], count);
            }
            if theme == "rogue_2" && count > 0
                && player["cursor"]["zone"].as_i64().unwrap_or(0) > 0
            {
                run_counter_add(state, &["goldEarned"], count);
            }
            if (matches!(theme, "rogue_4" | "rogue_5" | "rogue_6") || phantom_exploring) && count < 0 {
                run_counter_add(state, &["goldSpent"], count.saturating_neg());
            }
            if theme == "rogue_5" && count > 0 {
                run_counter_add(state, &["goldGained"], count);
            }
        }
        "HP" => {
            let before = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
            add_hp(player, "current", count);
            if theme != "rogue_1" || player["property"]["hp"]["max"].as_i64().unwrap_or(0) > 0 {
                clamp_hp_current(player);
            }
            if theme == "rogue_2" && count < 0 {
                let after = player["property"]["hp"]["current"].as_i64().unwrap_or(before);
                super::caerula_archive::lose_hp(state, before.saturating_sub(after));
            }
        }
        "HPMAX" => {
            if theme == "rogue_2" && count < 0 {
                let before = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
                let maximum = player["property"]["hp"]["max"].as_i64().unwrap_or(1);
                player["property"]["hp"]["max"] = json!(maximum.saturating_add(count).max(1));
                clamp_hp_current(player);
                let after = player["property"]["hp"]["current"].as_i64().unwrap_or(before);
                super::caerula_archive::lose_hp(state, before.saturating_sub(after));
            } else {
                add_hp(player, "current", count);
                add_hp(player, "max", count);
            }
        }
        "POPULATION" => {
            if (matches!(theme, "rogue_2" | "rogue_6") || phantom_exploring) && count > 0 {
                run_counter_add(state, &["hopeGained"], count);
            }
            let key = if count >= 0 { "max" } else { "cost" };
            let delta = if count >= 0 { count } else { -count };
            if let Some(property) = player.get("property").and_then(Value::as_object).cloned() {
                let mut property = property;
                let mut pop = property
                    .get("population")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let cur = pop.get(key).and_then(Value::as_i64).unwrap_or(0);
                pop.insert(key.to_string(), json!(cur.saturating_add(delta)));
                property.insert("population".into(), Value::Object(pop));
                player["property"] = Value::Object(property);
            }
        }
        "EXP" => {
            if theme == "rogue_2" && count > 0 {
                run_counter_add(state, &["expEarned"], count);
            }
            let before = player["property"]["level"].as_i64().unwrap_or(1);
            let rows = super::battle::player_level_table(detail);
            add_property_i64(player, "exp", count);
            if let Some(mut property) = player.get("property").and_then(Value::as_object).cloned() {
                let mut level = property.get("level").and_then(Value::as_i64).unwrap_or(1);
                let max_level = property
                    .get("maxLevel")
                    .and_then(Value::as_i64)
                    .unwrap_or(i64::MAX);
                let mut exp = property.get("exp").and_then(Value::as_i64).unwrap_or(0);
                while level < max_level {
                    let Some(row) = rows.iter().find(|row| row.level == level + 1) else {
                        break;
                    };
                    if row.exp <= 0 || exp < row.exp {
                        break;
                    }
                    exp -= row.exp;
                    level += 1;
                    if row.population_up != 0 {
                        super::caerula_modes::progress(pkg, current, player, "ITEM_GET", "POPULATION", row.population_up);
                        if matches!(theme, "rogue_2" | "rogue_6") || phantom_exploring {
                            run_counter_add(state, &["hopeGained"], row.population_up);
                        }
                        if let Some(pop) = property
                            .get("population")
                            .and_then(Value::as_object)
                            .cloned()
                        {
                            let mut pop = pop;
                            let cur = pop.get("max").and_then(Value::as_i64).unwrap_or(0);
                            pop.insert("max".into(), json!(cur.saturating_add(row.population_up)));
                            property.insert("population".into(), Value::Object(pop));
                        }
                    }
                    if row.squad_capacity_up != 0 {
                        let cur = property
                            .get("capacity")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        property.insert(
                            "capacity".into(),
                            json!(cur.saturating_add(row.squad_capacity_up)),
                        );
                    }
                    if row.max_hp_up != 0 {
                        if let Some(hp) = property.get("hp").and_then(Value::as_object).cloned() {
                            let mut hp = hp;
                            let cur = hp.get("max").and_then(Value::as_i64).unwrap_or(0);
                            hp.insert("max".into(), json!(cur.saturating_add(row.max_hp_up)));
                            let cur = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
                            hp.insert("current".into(), json!(cur.saturating_add(row.max_hp_up)));
                            property.insert("hp".into(), Value::Object(hp));
                        }
                    }
                }
                if matches!(theme, "rogue_4" | "rogue_5" | "rogue_6") {
                    run_counter_add(state, &["levelUps"], (level - before).max(0));
                }
                property.insert("level".into(), json!(level));
                property.insert("exp".into(), json!(exp));
                player["property"] = Value::Object(property);
                if theme == "rogue_2" {
                    super::caerula_archive::record_capacity(state, &player["property"])?;
                }
                if theme == "rogue_5" {
                    super::jiyuan_combat::level_rewards(state, pkg, current, player, before, now)?;
                }
                if theme == "rogue_6" {
                    super::blackstream_relics::triggers::level_rewards(
                        pkg, current, player, before,
                    );
                    super::blackstream_relic_archive::record_max(
                        state,
                        "maxCapacity",
                        player["property"]["capacity"].as_i64().unwrap_or(0),
                    )?;
                }
            }
        }
        "SQUAD_CAPACITY" => {
            add_property_i64(player, "capacity", count);
            if theme == "rogue_2" {
                super::caerula_archive::record_capacity(state, &player["property"])?;
            }
            if theme == "rogue_6" {
                super::blackstream_relic_archive::record_max(
                    state,
                    "maxCapacity",
                    player["property"]["capacity"].as_i64().unwrap_or(0),
                )?;
            }
            }
        "SHIELD" => add_property_i64(player, "shield", count),
        "RELIC" | "LEGACY" => {
            let id = actual.unwrap_or(id);
            if theme == "rogue_3" && count > 0 && player["state"].as_str() != Some("INIT") {
                run_counter_add(state, &["samiRelics"], count);
            }
            if theme == "rogue_6" {
                if count > 0 {
                    pushes.extend(super::blackstream_relics::gain(
                        state, pkg, detail, current, player, id, now,
                    )?);
                }
            } else {
                gain_exploration_relic(state, pkg, current, theme, id, now)?;
                if theme == super::sarkaz_mechanics::THEME && count > 0 {
                    pushes.extend(super::sarkaz_relics::on_gain(
                        state, pkg, detail, current, player, id, now,
                    )?);
                }
                if theme == "rogue_5" && count > 0 && relic_buffs(pkg, theme, id)
                    .is_some_and(|buffs| buffs.iter().any(|buff| buff.key == "wrath_pacify"))
                {
                    super::jiyuan_copper::pacify(state, pkg, current)?;
                }
                if theme == "rogue_5" && count > 0 {
                    if id == super::jiyuan_mechanics::SHUTTLE {
                        super::portal::reveal_current_shops(state, pkg, current, player, now)?;
                    }
                    for buff in relic_buffs(pkg, theme, id).into_iter().flatten() {
                        if buff.key != "immediate_reward" || buff.text("zone_type").is_some() {
                            continue;
                        }
                        let (Some(resource), Some(amount)) = (buff.text("id"), buff.num("count")) else { continue };
                        if resource != id && amount > 0.0 {
                            pushes.extend(grant_reward_item(
                                state, pkg, theme, detail, player, current,
                                &json!({"id":resource,"count":amount as i64}), now,
                            )?);
                        }
                    }
                    super::jiyuan_mechanics::on_story_relic(current, player, id);
                    for (resource, extra, multiplier) in
                        super::jiyuan_mechanics::random_item_multipliers(pkg, detail, current, player, id, now)
                    {
                        pushes.extend(grant_reward_item(
                            state, pkg, theme, detail, player, current,
                            &json!({"id":resource,"count":extra}), now,
                        )?);
                        pushes.push(super::push::message(
                            "rlv2ItemRandMultiply", json!({"id":resource,"mult":multiplier}),
                        ));
                    }
                }
                if theme == "rogue_1" && count > 0 {
                    if phantom_exploring {
                        run_counter_add(state, &["gainedRelics"], 1);
                    }
                    for buff in relic_buffs(pkg, theme, id).into_iter().flatten() {
                        if buff.key != "immediate_reward" {
                            continue;
                        }
                        let (Some(resource), Some(amount)) = (buff.text("id"), buff.num("count")) else { continue };
                        match roguelike_item_type(pkg, detail, &resource).as_deref() {
                            Some("HP") => apply_resource_gain(&mut player["property"], &resource, amount as i64),
                            Some("GOLD" | "POPULATION" | "SQUAD_CAPACITY" | "EXP" | "UPGRADE_TICKET") => {
                                pushes.extend(grant_reward_item(
                                    state, pkg, theme, detail, player, current,
                                    &json!({"id":resource,"count":amount as i64}), now,
                                )?);
                            }
                            _ => {}
                        }
                    }
                }
                if theme == "rogue_2" && count > 0 {
                    for buff in relic_buffs(pkg, theme, id).into_iter().flatten() {
                        let amount = buff.num("count").unwrap_or(0.0) as i64;
                        match buff.key.as_str() {
                            "immediate_reward" | "immediate_cost" => {
                                let Some(reward) = buff.text("id").filter(|reward| reward != id) else {
                                    continue;
                                };
                                let count = if buff.key == "immediate_cost" { -amount } else { amount };
                                if count != 0 {
                                    pushes.extend(grant_reward_item(
                                        state, pkg, theme, detail, player, current,
                                        &json!({"id":reward,"count":count}), now,
                                    )?);
                                }
                            }
                            "immediate_mutation" => dice::grant_immediate_mutation(state, detail, current, now, id)?,
                            "immediate_virtue" => dice::grant_immediate_virtues(
                                detail, current, now, id, amount.max(0) as usize,
                            ),
                            "upgrade_dice" => super::caerula_combat::upgrade_dice(pkg, current),
                            "count_a_to_b" if buff.text("id_a").as_deref() == Some("rogue_2_hp")
                                && buff.text("id_b").as_deref() == Some("rogue_2_shield") =>
                            {
                                let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
                                let converted = hp.saturating_sub(1).max(0);
                                add_hp(player, "current", -converted);
                                add_property_i64(player, "shield", converted);
                            }
                            _ => {}
                        }
                    }
                    pushes.extend(super::caerula_story::relic_ending_preview(current, player, id));
                }
                if theme == "rogue_3" && count > 0 {
                    for buff in relic_buffs(pkg, theme, id).into_iter().flatten() {
                        let sign = match buff.key.as_str() {
                            "immediate_reward" => 1,
                            "immediate_cost" => -1,
                            _ => continue,
                        };
                        let Some(resource) = buff.text("id") else { continue };
                        let Some(amount) = buff.num("count") else { continue };
                        let Some(kind) = roguelike_item_type(pkg, detail, &resource) else { continue };
                        if matches!(kind.as_str(), "HPMAX" | "HP" | "GOLD" | "VISION" | "CHAOS" | "CHAOS_PURIFY" | "CHAOS_LEVEL" | "SHIELD" | "POPULATION" | "SQUAD_CAPACITY" | "UPGRADE_TICKET") {
                            pushes.extend(grant_reward_item(
                                state, pkg, theme, detail, player, current,
                                &json!({"id":resource,"count":sign * amount as i64}), now,
                            )?);
                            if kind == "HPMAX" && sign * (amount as i64) < 0 {
                                for key in ["current", "max"] {
                                    let hp = &mut player["property"]["hp"][key];
                                    *hp = json!(hp.as_i64().unwrap_or(1).max(1));
                                }
                            }
                        }
                    }
                }
            }
            if count > 0 && theme != super::sarkaz_mechanics::THEME {
                let mut troop = current
                    .get("troop")
                    .cloned()
                    .unwrap_or_else(|| json!({ "chars": {} }));
                for _ in 0..count.min(10) {
                    super::training_effects::apply_band(state, pkg, theme, id, &mut troop)?;
                }
                current["troop"] = troop;
            }
        }
        "SCRAP" if theme == "rogue_6" => {
            for _ in 0..count.max(0) {
                pushes.extend(scrap::gain(state, pkg, current, id, now)?);
            }
        }
        "MAX_WEIGHT" if theme == "rogue_6" => {
            pushes.extend(scrap::adjust_limit(current, count)?);
        }
        "SPECIAL_ZONE_AP" if theme == "rogue_5" => {
            if !super::portal::change_sky_ap(current, player, count)? {
                consumable_add(current, id, count);
            }
        }
        "SPECIAL_ZONE_AP" if theme == "rogue_6" => {
            let remaining = current
                .pointer("/module/gridZone/stepRemain")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            current["module"]["gridZone"]["stepRemain"] =
                json!(remaining.saturating_add(count).max(0));
        }
        "LOCKED_TREASURE" => {
            // 官方钥匙路径：只有奖励带 _actual_id（客户端已开出的藏品 id）才扣钥匙并发藏品；
            // 没有 _actual_id 时秘匣留在背包等客户端后续开启（WEAK：骰子路径未实现）。
            if let Some(relic_id) = actual {
                let consts = detail.table("GameConst");
                let key_id = consts
                    .as_ref()
                    .and_then(|c| c.str("ChestKeyItemId"))
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{theme}_key"));
                let key_cnt = consts
                    .as_ref()
                    .and_then(|c| c.i64("ChestKeyCnt"))
                    .unwrap_or(1);
                let mut inv = inventory_obj(current);
                let mut consumable = inv
                    .get("consumable")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let have = consumable.get(&key_id).and_then(Value::as_i64).unwrap_or(0);
                if key_cnt > 0 && have >= key_cnt {
                    consumable.insert(key_id.clone(), json!(have - key_cnt));
                    inv["consumable"] = Value::Object(consumable);
                    current["inventory"] = inv;
                    super::caerula_modes::progress(pkg, current, player, "ITEM_COST", "KEY_POINT", key_cnt);
                    if theme == "rogue_2" && roguelike_item_type(pkg, detail, relic_id).as_deref() == Some("RELIC") {
                        pushes.extend(grant_reward_item(state, pkg, theme, detail, player, current, &json!({"id":relic_id,"count":1}), now)?);
                    } else {
                        gain_exploration_relic(state, pkg, current, theme, relic_id, now)?;
                    }
                }
            }
        }
        "CUSTOM_TICKET" if theme == "rogue_2" && id == "rogue_2_custom_ticket_purify" => {
            if count > 0 && !super::caerula_combat::purify_candidates(current).is_empty() {
                gain_recruit_ticket(state, pkg, player, current, id, now)?;
            }
        }
        "RECRUIT_TICKET" | "UPGRADE_TICKET" | "CUSTOM_TICKET"
            if kind != "CUSTOM_TICKET" || id.ends_with("_candle") =>
        {
            for _ in 0..count {
                gain_recruit_ticket(state, pkg, player, current, id, now)?;
            }
        }
        "VISION" if theme == "rogue_3" => {
            current["player"] = player.clone();
            super::sami_chaos::change_vision(current, pkg, count);
            super::sami_modes::record_vision(state, current)?;
            *player = current["player"].clone();
        }
        "CHAOS" | "CHAOS_PURIFY" | "CHAOS_LEVEL" if theme == "rogue_3" => {
            let before = current["module"]["chaos"]["value"].as_i64().unwrap_or(0);
            match kind.as_str() {
                "CHAOS" => super::sami_chaos::change(current, pkg, count),
                "CHAOS_PURIFY" => super::sami_chaos::change(current, pkg, count.saturating_neg()),
                _ => super::sami_chaos::change_level(current, pkg, count),
            }
            super::sami_chaos::growth_reward(state, pkg, current, player, before);
            super::sami_chaos::record_changes(state, pkg, current, now)?;
        }
        "TOTEM" if theme == "rogue_3" => {
            for _ in 0..count.max(0) {
                gain_sami_totem(state, pkg, current, id, now)?;
            }
        }
        "FRAGMENT" if theme == super::sarkaz_mechanics::THEME => {
            for _ in 0..count.max(0) {
                super::sarkaz_mechanics::add_fragment(state, pkg, current, id, now)?;
            }
        }
        "ACTIVE_TOOL" if theme == "rogue_1" && count > 0 => {
            add_active_tool(current, id, now);
            super::phantom_battle::record_collection(state, "activeTool", "activeToolsList", id)?;
            run_counter_add(state, &["activeTools"], 1);
        }
        "ACTIVE_TOOL" if matches!(theme, "rogue_3" | "rogue_4" | "rogue_5") && count > 0 => {
            add_active_tool(current, id, now);
            if theme == "rogue_5" {
                run_counter_add(state, &["activeTools"], 1);
            } else {
                super::collection::gain_item(state, pkg, now, "ACTIVE_TOOL")?;
            }
            // 这两个主题将战术道具收录在收藏品图鉴，旧道具被替换后仍须结算。
            if matches!(theme, "rogue_4" | "rogue_5") && current["game"]["mode"] == "NORMAL"
                && detail.table("ArchiveComp").and_then(|arc| arc.table("Relic"))
                    .is_some_and(|arc| super::scrap::row(&arc, "Relic", id).is_some())
            {
                if theme == "rogue_4" {
                    run_counter_add(state, &["sarkaz", "relics", id], 1);
                } else {
                    run_counter_add(state, &["archive", "relic", id], 1);
                }
            }
        }
        "MAX_WEIGHT" if theme == super::sarkaz_mechanics::THEME => {
            super::sarkaz_mechanics::limit_bonus(current, count);
        }
        "ABSTRACT_DISASTER" if theme == super::sarkaz_mechanics::THEME => {
            pushes.extend(super::sarkaz_era::clear(state, pkg, current)?);
        }
        "ACTIVE_TOOL" if theme == "rogue_2" && count > 0 => {
            add_active_tool(current, id, now);
            super::caerula_progress::note_collectible(state, id)?;
        }
        "ACTIVE_TOOL" if theme == "rogue_6" && count > 0 => {
            add_active_tool(current, id, now);
            super::blackstream_relic_archive::mark_attained(state, pkg, current, id, now)?;
            count_exploration_item(state, theme, 1);
            run_counter_add(state, &["activeTools"], 1);
        }
        "EXPLORE_TOOL" if theme == "rogue_3" && count > 0 => {
            super::sami_modes::gain_tool(state, current, id, count, now)?;
        }
        "EXPLORE_TOOL" if theme == "rogue_6" && count > 0 => {
            add_explore_tool(current, id, count, now);
            count_exploration_item(state, theme, count);
        }
        "COPPER" if theme == "rogue_5" && count > 0 => {
            for _ in 0..count {
                super::jiyuan_copper::offer_coin(state, pkg, current, player, id, now)?;
            }
        }
        "WRATH" if theme == "rogue_5" && count > 0 => {
            super::jiyuan_copper::gain_wrath(state, pkg, current, id)?;
        }
        "KEY_POINT" | "ACTIVE_TOOL" | "CUSTOM_TICKET" | "FRAGMENT" | "TOTEM_EFFECT" | "SCRAP"
        | "COPPER" | "COPPER_BUFF" | "COPPER_DRAW_NUM" | "DIVINATION_KIT" | "EXPLORE_TOOL"
        | "MAX_WEIGHT" => {
            consumable_add(current, id, count);
        }
        "DICE_POINT" => {
            // module 与 buff 也是 current 的兄弟节点（官方存档形状）。
            if let Some(dice) = current
                .get_mut("module")
                .and_then(|m| m.get_mut("dice"))
                .and_then(Value::as_object_mut)
            {
                let cur = dice.get("count").and_then(Value::as_i64).unwrap_or(0);
                dice.insert("count".into(), json!((cur + count).max(0)));
            }
        }
        "SAN_POINT" if theme == "rogue_2" => super::caerula_combat::add_light(current, count),
        "PILL" | "BIGPILL" if theme == "rogue_2" && count > 0 => {
            super::caerula_combat::evolve(current, kind == "BIGPILL", now);
        }
        "CAPSULE" => {
            if !id.is_empty() {
                if let Some(buff) = current.get_mut("buff").and_then(Value::as_object_mut) {
                    let mut capsule = json!({ "id": id, "ts": now, "active": false });
                    if theme == "rogue_1" && count > 0 {
                        let id = actual.unwrap_or(id);
                        let number = super::phantom_battle::record_collection(state, "capsule", "capsules", id)?;
                        capsule["id"] = json!(id);
                        capsule["ei"] = json!(number);
                    }
                    buff.insert("capsule".into(), capsule);
                    if count > 0 {
                        super::collection::gain_item(state, pkg, now, "CAPSULE")?;
                    }
                }
            }
        }
        "BP_POINT" => {
            let path = ["rlv2", "outer", theme, "bp", "point"];
            let cur = state.get_i64(&path).unwrap_or(0);
            let cap = sample_cap(pkg, theme, now).unwrap_or(i64::MAX);
            state.set_i64(&path, cur.saturating_add(count).min(cap).max(cur))?;
        }
        "NONE" | "BAND" | "GROW_POINT" | "RL_BP" | "RL_GP" => {}
        _ => consumable_add(current, id, count),
    }
    if phantom_exploring {
        super::phantom_opening::refresh_mission(state, pkg, player);
    }
    if theme == "rogue_2" && matches!(kind.as_str(), "RELIC" | "CAPSULE") {
        super::caerula_progress::note_symbols(state, current)?;
    }
    Ok(pushes)
}

/// 领取一组战斗奖励。
///
/// 官方语义（docs/research/rlv2-combat-loop.md §2.3 + 76 份 choose 抓包）：
/// - 请求 {index,sub}：index 选组、sub 选组内子项（同组多子项只在「多张券二选一」出现）；
/// - 只把该组 done 置 1 并发该子项 items；已选组/未知组按参考实现静默返回（不改档，返回 false）；
/// - 返回值表示是否改档。
/// - 发到招募券时前插 RECRUIT pending；EXP 走无三星加成的升级循环。
pub fn choose_battle_reward(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    index: i64,
    sub: i64,
) -> Result<(bool, Vec<Value>), RuleError> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let mut pending = common::pending_events(&player);
    let Some(pos) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_REWARD"))
    else {
        return Ok((false, Vec::new()));
    };
    if pos != 0 {
        return Err(RuleError::bad_request("请先处理前序事件"));
    }
    let Some(rewards) = pending[pos]
        .get("content")
        .and_then(|c| c.get("battleReward"))
        .and_then(|b| b.get("rewards"))
        .and_then(Value::as_array)
        .cloned()
    else {
        return Ok((false, Vec::new()));
    };
    let Some(group_pos) = rewards
        .iter()
        .position(|group| group.get("index").and_then(Value::as_i64) == Some(index))
    else {
        return Ok((false, Vec::new()));
    };
    let group = &rewards[group_pos];
    if group.get("done").and_then(Value::as_i64).unwrap_or(0) != 0 {
        return Ok((false, Vec::new()));
    }
    let Some(items) = group.get("items").and_then(Value::as_array) else {
        return Ok((false, Vec::new()));
    };
    // QA19 M1：sub 必须精确命中组内 item；不允许回退 items.first()（参考实现 reward.ts:21-22 不匹配即 no-op）。
    let Some(mut item) = items
        .iter()
        .find(|item| item.get("sub").and_then(Value::as_i64) == Some(sub))
        .cloned()
    else {
        return Ok((false, Vec::new()));
    };
    if theme == "rogue_1" && item["_actual_id"].as_str() == Some("1234") {
        let group = index.to_string();
        let path = ["rlv2", "run", "dramaRewards", &group];
        let actual = crate::ext::ext_get(state, &path)
            .filter(Value::is_string)
            .ok_or_else(|| RuleError::bad_request("当前剧目奖励已失效"))?;
        item["_actual_id"] = actual;
        crate::ext::ext_remove(state, &path)?;
    }
    let mission_before = (theme == "rogue_2").then(|| super::caerula_commission::resource(&player, &current)).flatten();
    let treasure = theme == "rogue_2" && item["id"].as_str() == Some("rogue_2_treasure");
    if treasure {
        let resources = match sub {
            0 => current["inventory"]["consumable"]["rogue_2_key"].as_i64().unwrap_or(0),
            1 => current["module"]["dice"]["count"].as_i64().unwrap_or(0),
            _ => 1,
        };
        if resources < 1 {
            return Err(RuleError::bad_request("开启漂流秘匣所需资源不足"));
        }
    }
    if let Some(group) = pending[pos]
        .get_mut("content")
        .and_then(|c| c.get_mut("battleReward"))
        .and_then(|b| b.get_mut("rewards"))
        .and_then(Value::as_array_mut)
        .and_then(|rewards| rewards.get_mut(group_pos))
    {
        group["done"] = json!(1);
    }
    player["pending"] = Value::Array(pending);
    let pushes = if treasure && sub != 0 {
        Vec::new()
    } else {
        grant_reward_item(state, pkg, &theme, &detail, &mut player, &mut current, &item, now)?
    };
    if theme == "rogue_1" {
        super::phantom_endings::update_route(&current, &mut player);
    }
    if treasure && sub == 1 {
        let left = current
            .get("module")
            .and_then(|module| module.get("dice"))
            .and_then(|dice| dice.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if left > 0 {
            if let Some(dice) = current
                .get_mut("module")
                .and_then(|module| module.get_mut("dice"))
                .and_then(Value::as_object_mut)
            {
                dice.insert("count".into(), json!(left - 1));
            }
            super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_COST", "DICE_POINT", 1);
            super::caerula_combat::on_spend_dice(pkg, &mut current, 1);
            let seq = next_event_index(state)?;
            let content = dice_event_content(
                pkg,
                &theme,
                now,
                seq,
                &current,
                &detail,
                "rogue_2_dicegroup_9",
                false,
                0,
                Vec::new(),
                pool_config.as_ref(),
            );
            crate::ext::ext_set(state, &["rlv2", "run", "treasure", &format!("e_{seq}")], item["_actual_id"].clone())?;
            let mut pending_now = player
                .get("pending")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let insert_at = pending_now
                .iter()
                .position(|event| {
                    event.get("type").and_then(Value::as_str) == Some("BATTLE_REWARD")
                })
                .unwrap_or(0);
            pending_now.insert(
                insert_at,
                json!({ "index": format!("e_{seq}"), "type": "DICE", "content": content }),
            );
            player["pending"] = Value::Array(pending_now);
            player["state"] = json!("PENDING");
            set_event_seq(state, seq + 1)?;
        }
    }
    if theme == "rogue_2" {
        super::caerula_commission::resources(&mut player, &current, mission_before);
    }
    current["player"] = player;
    // 选到抗干扰指数等奖励后按当前 cursor 重算可见列（官方 1681 vision2→3 扩列）。
    refresh_cursor_fog(state, &mut current)?;
    scrap::removal_delta(state, &current)?;
    state.set_value(&["rlv2", "current"], current)?;
    super::sami_modes::refresh_investigation_tasks(state, pkg)?;
    super::jiyuan_progress::update_challenge(state, pkg)?;
    super::sarkaz_challenge::update(state, pkg)?;
    Ok((true, pushes))
}

/// 结束战斗奖励界面。
///
/// 官方 51 份 finish 抓包：49 份 state=WAIT_MOVE + pending 清空并展开 map；另有 2 份在层终点
/// 立刻转入 PENDING（DICE/PREDICT）。层末判断与 leaveShop/selectChoice 共用同一 helper。
pub fn finish_battle_reward(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let pushes = finish_battle_reward_inner(&mut candidate, pkg, now)?;
    super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
    super::jiyuan_progress::update_challenge(&mut candidate, pkg)?;
    super::sarkaz_challenge::update(&mut candidate, pkg)?;
    *state = candidate;
    Ok(pushes)
}

fn finish_battle_reward_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut current = common::require_current(state)?;
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let mut pending = common::pending_events(&player);
    let Some(pos) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_REWARD"))
    else {
        return Err(RuleError::bad_request("当前没有待领取的战斗奖励"));
    };
    if pos != 0 {
        return Err(RuleError::bad_request("当前还有未完成的奖励事件"));
    }
    let event_index = pending[pos]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    pending.remove(pos);
    if theme == "rogue_1" {
        crate::ext::ext_remove(state, &["rlv2", "run", "dramaRewards"])?;
    }
    let still_pending = !pending.is_empty();
    player["pending"] = Value::Array(pending);
    player["state"] = json!(if still_pending {
        "PENDING"
    } else {
        "WAIT_MOVE"
    });

    let module_before = current.get("module").cloned();
    let inventory_before = current.get("inventory").cloned();
    let troop_before = current.get("troop").cloned();
    let mut map_changed = false;
    let mut pushes = Vec::new();
    let still_pending = player
        .get("pending")
        .and_then(Value::as_array)
        .map(|pending| !pending.is_empty())
        .unwrap_or(false);
    if !still_pending {
        let advance = advance_after_node_leave(
            state,
            pkg,
            now,
            &theme,
            &detail,
            &mut current,
            &mut player,
            &event_index,
        )?;
        map_changed = advance.map_changed;
        pushes = advance.pushes;
        if advance.map_changed {
            let mut pending = player
                .get("pending")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            pending.extend(advance.events);
            player["pending"] = Value::Array(pending);
            player["state"] = json!(advance.next_state);
        }
    }

    if theme == "rogue_6" {
        map_changed |=
            super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    }
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    if map_changed {
        scrap::removal_delta(state, &current)?;
        state.set_value(&["rlv2", "current", "map"], current["map"].clone())?;
        if theme == "rogue_6" {
            state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
        }
    }
    if theme == "rogue_5" {
        if current.get("module") != module_before.as_ref() {
            state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
        }
        if current.get("inventory") != inventory_before.as_ref() {
            state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
        }
    }
    if theme == super::sarkaz_mechanics::THEME {
        for (section, before) in [
            ("module", module_before.as_ref()),
            ("inventory", inventory_before.as_ref()),
            ("troop", troop_before.as_ref()),
        ] {
            if current.get(section) != before {
                state.set_value(&["rlv2", "current", section], current[section].clone())?;
            }
        }
    }
    // 官方 1687/1701：清事件后按 visited ∪ [cursor_x, cursor_x+vision-1] 重算迷雾，
    // 可见的战斗节点补齐预分配关卡（第二场战斗可直接开）。
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, &mut refreshed)?;
        if map_changed || refreshed.get("map") != current.get("map") {
            state.set_value(&["rlv2", "current", "map"], refreshed["map"].clone())?;
        }
    }
    Ok(pushes)
}

// 场景选项结算（/rlv2/selectChoice）
