use super::*;

pub(super) fn award_gold_in_zone(detail: &Record<'_>, current: &Value, zone: &str, amount: i64) -> i64 {
    if amount <= 0 {
        return amount;
    }
    let times = fusion_number(detail, current, zone, "获取的源石锭也变为", "倍").unwrap_or(1);
    amount.saturating_mul(times)
}

// Only newly earned gold reaches this wallet hook. A posted battle receipt
// already has its earning-floor multiplier; bank credits/refunds bypass it.
pub(crate) fn award_gold(pkg: &Package, current: &Value, id: &str, amount: i64) -> i64 {
    if id != GOLD || amount <= 0 {
        return amount;
    }
    let Some(zone) = current["player"]["cursor"]["zone"].as_i64() else {
        return amount;
    };
    pkg.rogue_detail(THEME).map_or(amount, |detail| {
        award_gold_in_zone(&detail, current, &zone.to_string(), amount)
    })
}

const GOLD_ON_ENTRY: &[&str] = &["rlv2", "run", "paranoiaEntryGold"];

pub(crate) fn move_resources(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    zone: i64,
    battle: bool,
) -> RuleResult {
    let zone = zone.to_string();
    let kind = if battle { "BAT" } else { "NOBAT" };
    for buff in active_buffs(pkg, current).filter(|buff| buff.key == "node_into_cost") {
        if !buff.text("node").is_some_and(|nodes| nodes.split(',').any(|node| node == kind)) {
            continue;
        }
        let count = (buff.num("count").unwrap_or(0.) as i64).max(0);
        match buff.text("id").as_deref() {
            Some("rogue_1_hp") => {
                inventory::spend_hp_keep_one(state, THEME, player, count);
            }
            Some("rogue_1_gold") => {
                let cost = count.min(player["property"]["gold"].i64_or_zero().max(0));
                add_property_i64(player, "gold", -cost);
                run_counter_add(state, &["goldSpent"], cost);
            }
            _ => {}
        }
    }
    let mut gold = 0;
    if zone_has(current, &zone, "variation_5") {
        if crate::ext::ext_get_i64(state, GOLD_ON_ENTRY).is_none() {
            let amount = player["property"]["gold"].i64_or_zero();
            crate::ext::ext_set_i64(state, GOLD_ON_ENTRY, amount)?;
        }
        gold += 1;
    }
    if battle && zone_has(current, &zone, "variation_19") {
        inventory::spend_hp_keep_one(state, THEME, player, 1);
        gold += 2;
    }
    if gold > 0 {
        let gold = pkg.rogue_detail(THEME)
            .map_or(gold, |detail| award_gold_in_zone(&detail, current, &zone, gold));
        add_property_i64(player, "gold", gold);
        run_counter_add(state, &["goldGained"], gold);
    }
    Ok(())
}

pub(crate) fn cross_zone(state: &mut PlayerState, player: &mut Value) -> RuleResult {
    if let Some(limit) = crate::ext::ext_get_i64(state, GOLD_ON_ENTRY) {
        let gold = player["property"]["gold"].i64_or_zero();
        player["property"]["gold"] = json!(gold.min(limit));
        crate::ext::ext_remove(state, GOLD_ON_ENTRY)?;
    }
    Ok(())
}

pub(crate) fn node_enter(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    node_type: i64,
    first_visit: bool,
    now: i64,
    event: i64,
) -> RuleResult {
    let capsule = drama_id(current);
    let mut player = current["player"].clone();
    move_resources(state, pkg, current, &mut player, zone, false)?;
    if first_visit {
        // Pay the real first landing, even if it has no drama or leads to a
        // subsequent scripted battle. The landing and its visited stamp commit together.
        let grants = active_buffs(pkg, current)
            .filter(|buff| buff.key == "node_into_reward"
                && buff.label_value("node").is_some_and(|nodes| nodes.split(',').any(|node| node.trim() == "NOBAT")))
            .filter_map(|buff| {
                let id = buff.text("id")?;
                detail.dict_record("Items", &id)?;
                let count = buff.num("count")?;
                (count.is_finite() && count > 0.0 && count.fract() == 0.0 && count <= f64::from(i32::MAX))
                    .then_some((id, count as i64))
            }).collect::<Vec<_>>();
        for (id, count) in grants {
            RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
        }
    }
    current["player"] = player.clone();
    let mut more = Vec::new();
    let mut retain = false;
    match (node_type, capsule) {
        (32, 9) => more.push(("rogue_1_hp".to_owned(), 1)),
        (32, 10) => more.push((GOLD.to_owned(), 3)),
        (32, 22 | 23) => {
            let mut rng = SeededRng::new(random::keyed(state, current, "castle-incident", &event.to_string()));
            if rng_chance(&mut rng, 0.5) {
                if capsule == 22 {
                    if let Some(id) = random_relic(state, detail, current, &mut rng, false) {
                        more.push((id, 1));
                    }
                } else {
                    more.push((GOLD.to_owned(), 10));
                }
            } else {
                inventory::spend_hp_keep_one(state, THEME, &mut player, 1);
                retain = true;
            }
        }
        (16, 5 | 12) | (128, 13) => {
            current["buff"]["capsule"]["active"] = json!(true);
            return Ok(());
        }
        (16, 18) => {
            inventory::spend_hp_keep_one(state, THEME, &mut player, 2);
            retain = true;
        }
        (16, 25) => {
            let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(1);
            let gold = player["property"]["gold"].i64_or_zero();
            inventory::spend_hp_keep_one(state, THEME, &mut player, hp / 2);
            add_property_i64(&mut player, "gold", -gold / 2);
            retain = true;
        }
        (128, 26) => {
            more.extend([
                ("rogue_1_hp".to_owned(), 3),
                ("rogue_1_population".to_owned(), 3),
                (GOLD.to_owned(), 3),
            ]);
            retain = true;
        }
        _ => return Ok(()),
    }
    for (id, count) in more {
        RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
    }
    current["player"] = player;
    if !retain {
        current["buff"]["capsule"] = Value::Null;
    } else if matches!(capsule, 18 | 25 | 26) {
        current["buff"]["capsule"]["active"] = json!(true);
    }
    Ok(())
}
