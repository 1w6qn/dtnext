use super::paradigms::pick;
use super::totems::totem_options;
use super::*;

fn effects(pkg: &Package, current: &Value, keys: &[&str]) -> Vec<(String, RelicBuff)> {
    content::slot_effects(pkg, current, THEME, keys)
}

fn move_reward(
    state: &mut PlayerState, pkg: &Package, current: &Value, buff: &RelicBuff, salt: &str,
) -> Option<(String, i64)> {
    let weights = buff.text("weights")?.split(',')
        .map(|text| text.parse::<usize>().ok()).collect::<Option<Vec<_>>>()?;
    let total = weights.iter().sum::<usize>();
    if total == 0 { return None; }
    let index = dtnext_rules_core::random::weighted_pick(
        &mut rng_for(state, current, salt), total, weights.into_iter().enumerate(),
    )?;
    let count = buff.text("counts")?.split(',').nth(index)?.parse().ok()?;
    let id = match buff.text("rewards")?.split(',').nth(index)? {
        "EMPTY" => return None,
        "pool_all_totem" => random_totem(state, current, pkg, &format!("totem|{salt}"))?,
        id => id.to_owned(),
    };
    Some((id, count))
}

pub(crate) fn node_rewards(
    state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>, current: &mut Value,
    node_type: i64, x: i64, now: i64, event: i64,
) -> RuleResult {
    let vision = exploration::vision_value(&current["module"]);
    let direction = current["player"]["cursor"]["position"]["x"].as_i64()
        .map(|old| if old == x { "VERTICAL" } else { "HORIZONTAL" });
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type);
    let mut grants = Vec::new();
    if node_type == EV_PORTAL && rogue_3_modes::investigation(current) == Some(4) {
        grants.push(("rogue_3_vision".to_owned(), 1));
    }
    for (slot, buff) in effects(pkg, current, &["move_reward", "condition_node_into_reward", "node_into_reward"]) {
        if let Some(id) = buff.text("condition_id") {
            let threshold = buff.num("condition_count").unwrap_or(0.0) as i64;
            if id != "rogue_3_vision" || !match buff.text("condition").as_deref() {
                Some("UPPER") => vision <= threshold,
                Some("LOWER") => vision >= threshold,
                _ => false,
            } {
                continue;
            }
        }
        if buff.key == "move_reward" {
            if direction.is_some() && buff.text("move_type").as_deref() == direction {
                let salt = format!("move|{event}|{slot}");
                grants.extend(move_reward(state, pkg, current, &buff, &salt));
            }
        } else if buff.text("node").is_some_and(|types| types.split(',').any(|ty| {
            Some(ty) == node || (ty == "NOBAT" && node_type != 0 && node_type & (7 | EV_BATTLE_SHOP | 134_217_728) == 0)
        })) {
            if let (Some(id), Some(count)) = (buff.text("id"), buff.num("count")) {
                grants.push((id, count as i64));
            }
        }
    }
    if !grants.is_empty() {
        let mut player = current["player"].take();
        for (id, count) in grants {
            RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
        }
        current["player"] = player;
    }
    Ok(())
}

pub(crate) fn chaos_exp_bonus(pkg: &Package, current: &Value) -> i64 {
    let level = current["module"]["chaos"]["level"].i64_or_zero();
    effects(pkg, current, &["chaos_player_exp_up"]).into_iter().map(|(_, buff)| {
        let step = (buff.num("count").unwrap_or(1.0) as i64).max(1);
        (level / step) * (100.0 * buff.num("up").unwrap_or(0.0)).round() as i64
    }).sum()
}

/// A completed defeat can stack resources explicitly awarded after a battle,
/// but it does not roll victory rewards or increment elite-victory counters.
pub(crate) fn defeat_layers(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, battle_id: &str,
) -> RuleResult {
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("battle-defeat-layer|{battle_id}")));
    if crate::battle::layers::advance(pkg, current, THEME, "layer_after_battle_data", |_, buff| {
        if buff.text("suffix").is_some()
            || buff.num("is_success").is_some_and(|value| value != 0.0)
            || !rng_chance(&mut rng, buff.num("prob").unwrap_or(1.0))
        {
            return None;
        }
        Some(buff.num("scale").unwrap_or(1.0) as i64)
    }) {
        state.save_part("inventory", &current["inventory"])?;
    }
    Ok(())
}

pub(crate) fn victory_effects(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    battle_id: &str,
    node_type: i64,
) -> RuleResult<i64> {
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("victory|{battle_id}")));
    let before = player["property"]["hp"]["current"].i64_or_zero();
    for (slot, buff) in effects(pkg, current, &["layer_after_battle_data", "battle_extra_reward"]) {
        if !rng_chance(&mut rng, buff.num("prob").unwrap_or(1.0)) {
            continue;
        }
        if buff.key == "layer_after_battle_data" {
            let layer = &mut current["inventory"]["relic"][&slot]["layer"];
            let old = layer.i64_or_zero();
            let max = buff.num("max").unwrap_or(i64::MAX as f64) as i64;
            let new = old.saturating_add(buff.num("scale").unwrap_or(1.0) as i64).min(max);
            if new != old {
                *layer = json!(new);
                state.set_value(&["rlv2", "current", "inventory", "relic", &slot, "layer"], json!(new))?;
            }
        } else {
            let count = buff.num("count").unwrap_or(0.0) as i64;
            match buff.text("id").as_deref() {
                Some("rogue_3_hp") => {
                    if count < 0 {
                        inventory::spend_hp_keep_one(state, THEME, player, count.saturating_neg());
                    } else {
                        add_hp(player, "current", count);
                    }
                    clamp_hp_current(player);
                }
                Some("rogue_3_gold") => {
                    rogue_3_modes::grant_gold(state, player, count);
                }
                Some("rogue_3_population") => {
                    let max = &mut player["property"]["population"]["max"];
                    *max = json!(max.as_i64().unwrap_or(0).saturating_add(count));
                }
                _ => {}
            }
        }
    }
    if let Some(node) = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
        if crate::battle::layers::advance(pkg, current, THEME, "layer_after_battle_node", |_, buff| {
            (buff.label_value("node") == Some(node)).then_some(1)
        }) {
            state.save_part("inventory", &current["inventory"])?;
        }
    }
    Ok(player["property"]["hp"]["current"].as_i64().unwrap_or(before) - before)
}

pub(crate) fn battle_boxes(
    state: &mut PlayerState,
    rules: &crate::battle::ChestRules,
    detail: &Record<'_>, current: &Value, stage: &str, battle_id: &str,
) -> RuleResult<Value> {
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("boxes|{battle_id}")));
    let guaranteed = rogue_3_modes::investigation(current) == Some(3);
    crate::battle::roll_chests(rules, detail, stage, &mut rng, 1.0, guaranteed)
}

pub(crate) fn box_gold(pkg: &Package, current: &Value, report: &Value) -> i64 {
    let consts = some_or!(pkg.rogue_detail(THEME).and_then(|detail| detail.table("GameConst")), return 0);
    let bonuses = effects(pkg, current, &["extra_gold_from_chest"]);
    let events = &report["battleData"]["stats"]["extraBattleInfo"];
    [
        ("NormBoxTrapId", 2),
        ("RareBoxTrapId", 4),
        ("BadBoxTrapId", 10),
    ]
    .into_iter()
    .filter_map(|(field, gold)| {
        let id = consts.str(field)?;
        let key = format!("SIMPLE,{id},{id}");
        let count = crate::battle::facts::event_values(events, &key)
            .next()
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 99);
        let extra: i64 = bonuses.iter()
            .filter(|(_, buff)| buff.text("id").as_deref() == Some(id))
            .filter_map(|(_, buff)| buff.num("count").map(|count| count as i64))
            .sum();
        Some(count * (gold + extra))
    })
    .sum()
}

pub(crate) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    node_type: i64,
    zone: i64,
    battle_id: &str,
) -> RuleResult<Vec<Vec<Value>>> {
    let battle_rng = |state: &mut PlayerState, source: &str| {
        SeededRng::new(random::keyed(state, current, "battle", &format!("{source}|{battle_id}")))
    };
    let mut rng = battle_rng(state, "sami-reward");
    let boss = node_type & 4 != 0;
    let elite = node_type & 2 != 0;
    let gold = if boss {
        4
    } else if elite {
        4 + zone.min(6) / 2
    } else {
        2 + zone.min(6) / 2
    };
    let mut groups = Vec::new();
    for (slot, buff) in effects(pkg, current, &["add_totem_drop"]) {
        if rng_chance(&mut rng, buff.num("rate").unwrap_or(0.0)) {
            if let Some(id) = pick_totem(pkg, &mut battle_rng(state, &format!("extra-totem|{slot}"))) {
                groups.push(vec![json!({"id":id,"count":1,"sub":0})]);
            }
        }
    }
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return Ok(groups);
    }
    groups.insert(0, vec![json!({"id":"rogue_3_gold","count":gold,"sub":0})]);
    let source = View::new(THEME).with_package(pkg)
        .definition_if_present(Phase::BattleReward, "rogue_3_feature_totem_drop")
        .or_bad_request("当前内容包缺少萨米战斗密文板掉落规则")?;
    let totem_count = if boss {
        let config = source.rows("totem_drop_boss").next().or_bad_request("当前内容包缺少首领密文板掉落槽")?;
        config.entries.iter().filter(|(key,_,pool)| {
            key.strip_prefix("pool").and_then(|n|n.parse::<usize>().ok()).is_some_and(|n|n>0)
                && pool.as_deref().is_some_and(|p|!p.is_empty())
        }).count()
    } else {
        let kind = if elite {"BATTLE_ELITE"} else if node_type & 1 != 0 {"BATTLE_NORMAL"} else {"EVENTS"};
        let target = EffectQuery::new("totem_drop", "rate", Stack::First)
            .with_label("node_type", kind).with_label("pool", "pool_all_totem");
        let chance = source.rows("totem_drop").find(|buff| target.matches(buff))
            .and_then(|b| b.num("rate")).filter(|p|(0.0..=1.0).contains(p))
            .or_bad_request("当前内容包未给出该类战斗密文板掉率")?;
        if rng_chance(&mut rng,chance) {
            let choices = View::new(THEME).with_package(pkg).with_current(current)
                .profile_amount(Phase::BattleReward, "base_totem_choices").filter(|v|v.is_finite() && v.fract()==0.0 && *v>0.0 && *v<=u16::MAX as f64)
                .or_bad_request("缺少萨米普通战斗密文板基础选择数")?;
            choices as usize
        } else {0}
    };
    let mut totems = Vec::new();
    for n in 0..totem_count {
        if let Some(id) = pick_totem(pkg, &mut battle_rng(state, &format!("totem|{n}"))) {
            totems.push(json!({"id":id,"count":1,"sub":n}));
        }
    }
    if !totems.is_empty() {
        let extra = crate::development::effects::run(
            state, pkg, THEME, crate::development::effects::Effect::TotemOptions,
        );
        if extra > 0 {
            let mut remaining = totem_options(pkg).unwrap_or_default();
            remaining.retain(|id| !totems.iter().any(|item| item["id"].as_str() == Some(*id)));
            let mut rng = battle_rng(state, "growth-totem-choice");
            for _ in 0..extra {
                if remaining.is_empty() { break; }
                let Some(&id) = pick(&remaining, &mut rng) else { break; };
                remaining.retain(|candidate| *candidate != id);
                totems.push(json!({"id":id,"count":1,"sub":totems.len()}));
            }
        }
        groups.push(totems);
    }
    if rng.next_f64() < 0.25 {
        groups.push(vec![json!({"id":"rogue_3_vision","count":1,"sub":0})]);
    } else if rng.next_f64() < 0.2 {
        groups.push(vec![json!({"id":"rogue_3_hp","count":1,"sub":0})]);
    }
    if boss || elite || rng.next_f64() < 0.35 {
        let pool = crate::archive::relics::pool(state, detail, current, THEME);
        if let Some(id) = pick(&pool, &mut rng) {
            let mut items = vec![json!({"id":id,"count":1,"sub":0})];
            let mut extras = battle_rng(state, "clover");
            crate::battle::extend_collectible_choices(
                pkg, current, &mut items, pool.iter().map(String::as_str), None, &mut extras,
            );
            groups.push(items);
        }
    }
    Ok(groups)
}
