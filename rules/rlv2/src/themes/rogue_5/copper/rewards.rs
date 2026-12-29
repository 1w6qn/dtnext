use super::*;

pub(super) fn coin_lost(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    item: &Value,
    now: i64,
) -> RuleResult {
    let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { return Ok(()) };
    let buffs = coin_buffs(pkg, coin).into_iter()
        .filter(|buff| buff.text("trig_type").as_deref() == Some("COST"));
    apply_reward_buffs(state, pkg, current, buffs, item["layer"].i64_or_zero(), now)
}

fn immediate_cost(player: &Value, id: &str, count: i64) -> i64 {
    let property = &player["property"];
    let available = match id {
        GOLD => property["gold"].i64_or_zero(),
        "rogue_5_hp" => property["hp"]["current"].as_i64().unwrap_or(1).saturating_sub(1),
        _ => count,
    };
    count.min(available).max(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CoinReceipt {
    Initial,
    Added,
    Used,
}

pub(super) fn record_noninitial_coin(state: &mut PlayerState, pkg: &Package, coin: &Record<'_>) {
    if has_lucky_level(pkg, coin, "LOW") {
        run_counter_add(state, &["bandProgress", "lowCoins"], 1);
    }
}

pub(super) fn coin_gained(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coin: &Record<'_>,
    current: &mut Value,
    now: i64,
    receipt: CoinReceipt,
) -> RuleResult {
    record_coin(state, coin)?;
    if receipt == CoinReceipt::Added {
        record_noninitial_coin(state, pkg, coin);
    }
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let gain_buffs = if receipt != CoinReceipt::Used {
        held_buffs(pkg, current)
    } else {
        Vec::new()
    };
    let mut player = current["player"].take();
    let sky = player["cursor"]["zone"].as_i64().is_some_and(|zone| {
        current["map"]["zones"][zone.to_string()]["type"].as_str() == Some("SP")
    });
    for buff in coin_buffs(pkg, coin) {
        let count = buff.num("count").unwrap_or(1.0) as i64;
        let Some(id) = buff.text("id") else { continue };
        match buff.key.as_str() {
            "immediate_reward" | "immediate_cost"
                if buff.text("trig_type").as_deref() == Some("GAIN")
                    && (buff.text("zone_type").as_deref() != Some("SPZONE") || sky) =>
            {
                let count = if buff.key == "immediate_cost" {
                    -immediate_cost(&player, &id, count)
                } else {
                    count
                };
                RunRewards::new(pkg, THEME, &detail, now).give(state, &mut player, current, &id, count)?;
            }
            "secret_into_reward_once"
                if !sky && buff.text("trig_type").as_deref() == Some("GAIN") =>
            {
                consumable_add(current, &id, count);
            }
            _ => {}
        }
    }
    let rewards = RunRewards::new(pkg, THEME, &detail, now);
    for buff in gain_buffs.into_iter().filter(|buff| buff.key == "copper_gain_reward") {
        if !buff.label_value("lucky_level").is_some_and(|level| has_lucky_level(pkg, coin, level)) {
            continue;
        }
        let id = buff.label_value("id").or_internal("原包通宝入盒奖励缺少物品编号")?;
        let count = buff.num("count").filter(|n| n.fract() == 0.0 && *n > 0.0 && *n < i64::MAX as f64)
            .or_internal("原包通宝入盒奖励数量无效")?;
        rewards.give(state, &mut player, current, id, count as i64)?;
    }
    current["player"] = player;
    Ok(())
}

pub(super) fn apply_draw_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    draw: &Value,
    now: i64,
) -> RuleResult {
    // Confirmation settles the already selected slots before redraw can change the bag.
    let fresh = fresh_draw_coins(coins, current, draw);
    let sky = current["player"]["cursor"]["zone"].as_i64()
        .is_some_and(|zone| crate::portal::is_sky_zone(current, zone));
    let mut effects = Vec::new();
    for coin in &fresh {
        let buffs = draw_coin_buffs(pkg, coin, sky);
        let pair = paired_draw_gold(pkg, &buffs, &fresh)?;
        for (index, buff) in buffs.into_iter().enumerate() {
            if let Some((cost, reward, gross, rebate)) = pair {
                if index == cost {
                    effects.push(RewardEffect::PairedGold { gross, rebate });
                    continue;
                }
                if index == reward {
                    continue;
                }
            }
            effects.push(RewardEffect::Native(buff));
        }
    }
    apply_reward_effects(state, pkg, current, effects, 0, now)
}

fn fresh_draw_coins<'a, 'b>(
    coins: &'a BTreeMap<&str, Record<'b>>, current: &Value, draw: &Value,
) -> Vec<&'a Record<'b>> {
    let mut seen = BTreeSet::new();
    draw["copper"].array_items()
        .filter_map(Value::as_str)
        .filter(|index| draw["hitReason"][index].as_i64() != Some(2) && seen.insert(*index))
        .filter_map(|index| current["module"]["copper"]["bag"][index]["id"].as_str())
        .filter_map(|id| coins.get(id))
        .collect()
}

fn paired_draw_gold(
    pkg: &Package,
    buffs: &[RelicBuff],
    fresh: &[&Record<'_>],
) -> RuleResult<Option<(usize, usize, i64, i64)>> {
    let mut cost = None;
    let mut reward = None;
    for (index, buff) in buffs.iter().enumerate() {
        let extra = buff.label_value("extra_cond_lucky_level_drawn");
        let per = buff.label_value("per_lucky_level_drawn");
        if extra.is_none() && per.is_none() {
            continue;
        }
        RuleError::internal_if(buff.label_value("id") != Some(GOLD), "通宝条件报价不是原生源石锭")?;
        let quantity = |key| buff.num(key)
            .filter(|n| n.is_finite() && *n > 0.0 && n.fract() == 0.0 && *n <= f64::from(i32::MAX))
            .map(|n| n as i64).or_internal("原包通宝条件报价数量无效");
        match (buff.key.as_str(), extra, per) {
            ("immediate_cost", Some(kind), None) if cost.is_none() => {
                cost = Some((index, kind, quantity("count")?, quantity("count_extra")?));
            }
            ("immediate_reward", None, Some(kind)) if reward.is_none() => {
                reward = Some((index, kind, quantity("count")?));
            }
            _ => return Err(RuleError::internal("原包通宝条件报价不明确")),
        }
    }
    match (cost, reward) {
        (None, None) => Ok(None),
        (Some((cost_index, kind, gross, extra)), Some((reward_index, reward_kind, rebate)))
            if matches!(kind, "LOW" | "MID" | "HIGH") && kind == reward_kind && extra == rebate =>
        {
            let units = fresh.iter().filter(|coin| has_lucky_level(pkg, coin, kind)).count() as i64;
            Ok(Some((cost_index, reward_index, gross, rebate.saturating_mul(units))))
        }
        _ => Err(RuleError::internal("原包通宝费用和返还条件不配对")),
    }
}

pub(crate) fn newly_drawn_buffs(pkg: &Package, current: &Value, draw: &Value) -> Vec<RelicBuff> {
    let Some(module) = document(pkg, "Copper") else { return Vec::new() };
    drawn_buffs(pkg, &records(&module, "CopperData"), current, draw)
}

fn drawn_buffs(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &Value,
    draw: &Value,
) -> Vec<RelicBuff> {
    let sky = current["player"]["cursor"]["zone"].as_i64()
        .is_some_and(|zone| crate::portal::is_sky_zone(current, zone));
    fresh_draw_coins(coins, current, draw).into_iter()
        .flat_map(|coin| draw_coin_buffs(pkg, coin, sky))
        .collect()
}

fn draw_coin_buffs(pkg: &Package, coin: &Record<'_>, sky: bool) -> Vec<RelicBuff> {
    coin_buffs(pkg, coin).into_iter().filter(|buff| {
            let zone = buff.text("zone_type");
            // 690cf020 中鸿蒙开荒的界园票券效果省略了 trig_type。
            let on_draw = match buff.text("trig_type").as_deref() {
                Some("TAKE_OUT") => true,
                None => buff.key == "immediate_reward" && zone.as_deref() == Some("NORMAL"),
                _ => false,
            };
            on_draw && match zone.as_deref() {
                Some("NORMAL") => !sky,
                Some("SPZONE") => sky,
                _ => true,
            }
        })
        .collect()
}

pub(crate) fn lucky_counts(
    pkg: &Package,
    current: &Value,
    slots: Option<&[Value]>,
    drawn_only: bool,
) -> BTreeMap<&'static str, i64> {
    let mut counts = BTreeMap::new();
    let Some(module) = document(pkg, "Copper") else { return counts };
    let Some(bag) = current["module"]["copper"]["bag"].as_object() else { return counts };
    let coins = records(&module, "CopperData");
    for (index, item) in bag {
        if drawn_only && !drawn(item)
            || slots.is_some_and(|slots| !slots.iter().any(|slot| slot.as_str() == Some(index)))
        {
            continue;
        }
        let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
        for kind in ["LOW", "MID", "HIGH"] {
            if has_lucky_level(pkg, coin, kind) {
                *counts.entry(kind).or_insert(0) += 1;
            }
        }
    }
    counts
}

enum RewardEffect {
    Native(RelicBuff),
    PairedGold { gross: i64, rebate: i64 },
}

pub(super) fn apply_reward_buffs(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    buffs: impl Iterator<Item = RelicBuff>,
    layer: i64,
    now: i64,
) -> RuleResult {
    apply_reward_effects(state, pkg, current, buffs.map(RewardEffect::Native), layer, now)
}

fn apply_reward_effects(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    effects: impl IntoIterator<Item = RewardEffect>,
    layer: i64,
    now: i64,
) -> RuleResult {
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let grant = RunRewards::new(pkg, THEME, &detail, now);
    let mut player = current["player"].take();
    for effect in effects {
        let gold = player["property"]["gold"].i64_or_zero().max(0);
        let buff = match effect {
            RewardEffect::Native(buff) => buff,
            RewardEffect::PairedGold { gross, rebate } => {
                // count_extra names the same credit as the reward row;
                // never grant both. Retain the existing cost-first balance
                // floor: the package does not specify taking credit against it.
                let paid = gross.min(gold);
                if paid > 0 {
                    grant.give(state, &mut player, current, GOLD, -paid)?;
                }
                if rebate > 0 {
                    grant.give(state, &mut player, current, GOLD, rebate)?;
                }
                continue;
            }
        };
        let count = buff.num("count").unwrap_or(1.) as i64;
        let (id, count) = match buff.key.as_str() {
            "immediate_reward" | "copper_change_reward" => (buff.text("id"), count),
            "immediate_cost" => {
                let Some(id) = buff.text("id") else { continue };
                let cost = immediate_cost(&player, &id, count);
                (Some(id), -cost)
            }
            "secret_into_reward_once" if buff.text("id").as_deref() == Some("rogue_5_copper_buff_U_6_sp") => {
                let path = &["rlv2", "run", "sky", "copperReveal"];
                let pending = crate::ext::ext_get_i64(state, path).unwrap_or_default();
                crate::ext::ext_set_i64(state, path, pending.saturating_add(count))?;
                continue;
            }
            "count_a_extra_b" if buff.text("id_a").as_deref() == Some(GOLD) => {
                let divisor = buff.num("divisor").unwrap_or(1.).max(1.) as i64;
                let limit = buff.num("limit_max").unwrap_or(f64::MAX) as i64;
                (buff.text("id_b"), (gold / divisor).min(limit))
            }
            "copper_layer_reward" => (buff.text("id"), layer * count),
            "convert_a_to_b" => {
                let Some(source) = buff.text("id_a") else { continue };
                let available = match source.as_str() {
                    GOLD => gold,
                    "rogue_5_hp" => (player["property"]["hp"]["current"].as_i64().unwrap_or(1) - 1).max(0),
                    _ => continue,
                };
                let cost = available.min(buff.num("limit_cost").unwrap_or(f64::MAX) as i64);
                if cost <= 0 { continue }
                grant.give(state, &mut player, current, &source, -cost)?;
                let per = buff.num("per_a").unwrap_or(1.).max(1.) as i64;
                (buff.text("id_b"), cost / per * buff.num("per_b").unwrap_or(1.) as i64)
            }
            _ => continue,
        };
        let Some(id) = id.filter(|_| count != 0) else { continue };
        if matches!(id.as_str(), "pool_relic_rdm" | "pool_battle_1") {
            let random = crate::random::draw(state, current, "coin-relic", &id)?;
            for relic in rogue_5_mechanics::pick_relics(state, &detail, current, false, random, count as usize)? {
                grant.give(state, &mut player, current, &relic, 1)?;
            }
            continue;
        }
        grant.give(state, &mut player, current, &id, count)?;
        if id == GOLD {
            player["property"]["gold"] =
                json!(player["property"]["gold"].i64_or_zero().max(0));
        }
    }
    current["player"] = player;
    Ok(())
}

pub(crate) fn active_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    let module = some_or!(document(pkg, "Copper"), return Vec::new());
    let coins = records(&module, "CopperData");
    current["module"]["copper"]["bag"].as_object()
        .into_iter()
        .flat_map(|bag| bag.values())
        .flat_map(|item| {
            item["id"]
                .as_str()
                .and_then(|id| coins.get(id))
                .into_iter()
                .flat_map(|coin| coin_buffs(pkg, coin))
                .filter(move |buff| match buff.text("trig_type").as_deref() {
                    Some("TAKE_OUT") => drawn(item),
                    Some("GAIN") => matches!(
                        buff.key.as_str(),
                        "node_finish_reward" | "battle_extra_drop" | "node_extra_exp" | "unlock_system"
                            | "expedition_extra_pool_reward"
                    ),
                    _ => false,
                })
        })
        .collect()
}

pub(crate) fn gain_count(pkg: &Package, current: &Value, id: &str, count: i64) -> i64 {
    if count <= 0 || !matches!(id, GOLD | "rogue_5_shield" | "rogue_5_population") {
        return count;
    }
    active_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == "extra_gain_on_gain_add"
            && buff.text("id1").as_deref() == Some(id)
            && buff.text("id2").as_deref() == Some(id))
        .filter_map(|buff| buff.num("add"))
        .fold(count, |total, add| total.saturating_add(add as i64))
}

pub(crate) fn grant_nonbattle_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    now: i64,
) -> RuleResult {
    let zone = current["player"]["cursor"]["zone"].i64_or_zero();
    let key = if crate::portal::is_sky_zone(current, zone) { "node_sky" } else { "node" };
    let mut player = current["player"].take();
    for buff in active_buffs(pkg, current) {
        if buff.key != "node_finish_reward" || buff.text(key).as_deref() != Some("NOBAT") {
            continue;
        }
        let Some(id) = buff.text("id") else { continue };
        let count = buff.num("count").unwrap_or(1.0) as i64;
        RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
    }
    current["player"] = player;
    Ok(())
}

fn sculpture_tickets(pkg: &Package, current: &Value, deaths: i64) -> i64 {
    if deaths <= 0 { return 0; }
    let Some(module) = document(pkg, "Copper") else { return 0; };
    let rows = records(&module, "CopperData");
    let ticket_per_death = current["module"]["copper"]["bag"].object_values()
        .filter(|item| drawn(item))
        .filter_map(|item| rows.get(item["id"].as_str()?))
        .filter_map(|row| {
            let buffs = coin_buffs(pkg, row);
            buffs.iter().any(|buff| {
                buff.key == "global_buff_normal"
                    && buff.label_value("trig_type") == Some("TAKE_OUT")
                    && buff.label_value("key") == Some("rogue_5_trap_rgdysm_dead_log")
                    && buff.label_value("selector.char") == Some(super::super::battle::SCULPTURE)
                    && buff.label_value("selector.profession") == Some("trap")
            }).then_some(())?;
            buffs.iter().find_map(|buff| {
                if buff.key != "battle_event_drop_extra"
                    || buff.label_value("trig_type") != Some("TAKE_OUT")
                    || buff.label_value("id") != Some(TICKET)
                    || buff.num("drop_event_index").unwrap_or_default() != 0.0
                {
                    return None;
                }
                let count = buff.num("count")?;
                (count.is_finite() && count > 0.0 && count.fract() == 0.0).then_some(count as i64)
            })
        }).fold(0_i64, i64::saturating_add);
    deaths.saturating_mul(ticket_per_death)
}

pub(crate) fn battle_drops(
    pkg: &Package,
    current: &Value,
    rewards: &mut Vec<Value>,
    include_ordinary: bool,
    sculpture_deaths: i64,
) -> Option<usize> {
    let first = rewards.len();
    let mut drops = BTreeMap::<String, i64>::new();
    if include_ordinary {
        for buff in active_buffs(pkg, current) {
            if buff.key == "battle_extra_drop" {
                if let Some(id) = buff.text("id") {
                    *drops.entry(id).or_default() += buff.num("count").unwrap_or(1.0) as i64;
                }
            }
        }
    }
    let extra = sculpture_tickets(pkg, current, sculpture_deaths);
    if extra > 0 {
        let tickets = drops.entry(TICKET.to_owned()).or_default();
        *tickets = tickets.saturating_add(extra);
    }
    for (id, count) in drops {
        if count > 0 {
            rewards.push(json!({
                "index": rewards.len(),
                "done": 0,
                "exDrop": true,
                "exDropSrc": "COPPER_EXTRA",
                "items": [{"id": id, "count": count, "sub": 0}],
            }));
        }
    }
    (first < rewards.len()).then_some(first)
}
