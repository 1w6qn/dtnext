use dtnext_rules_core::prelude::*;
use super::super::*;
use dtnext_data::record::key_values;

const THEME: &str = "rogue_1";
const CAPSULE_PREFIX: &str = "rogue_1_capsule_";
const GOLD: &str = "rogue_1_gold";
const SCARLET_FIRST: i64 = 14;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rogue1BattleFacts {
    pub boxes_taken: i64,
}

pub(in crate::rlv2) fn report(pkg: &Package, report: &Value) -> Rogue1BattleFacts {
    let stats = &report["battleData"]["stats"];
    let info = &stats["extraBattleInfo"];
    let boxes_taken = pkg.rogue_detail(THEME)
        .and_then(|detail| detail.table("GameConst"))
        .and_then(|consts| consts.str("GoldChestTrapId"))
        .filter(|id| !id.is_empty())
        .map_or(0, |id| {
            let key = format!("SIMPLE,{id},{id}");
            info[&key]
                .as_i64()
                .or_else(|| {
                    info.as_array()?.iter().find_map(|entry| {
                        (entry["Key"].as_str() == Some(key.as_str()))
                            .then(|| entry["Value"].as_i64())
                            .flatten()
                    })
                })
                .unwrap_or(0)
                .max(0)
        });
    Rogue1BattleFacts { boxes_taken }
}

fn stage_row<'a>(detail: &Record<'a>, stage: &str) -> Option<Record<'a>> {
    key_values(detail.list("Stages")).find_map(|(id, row)| (id == stage).then_some(row))
}

pub(super) fn draw<T>(rng: &mut SeededRng, mut pool: Vec<T>) -> Option<T> {
    (!pool.is_empty()).then(|| pool.swap_remove(rng_below(rng, pool.len())))
}

fn battle_capsule(id: i64, elite: bool) -> bool {
    matches!(id, 1..=3 | 6 | 14..=16 | 19) || (elite && matches!(id, 7 | 8 | 20 | 21))
}

pub(in crate::rlv2) fn drama_id(current: &Value) -> i64 {
    current["buff"]["capsule"]["id"]
        .as_str()
        .and_then(|id| id.strip_prefix(CAPSULE_PREFIX))
        .and_then(|id| id.parse().ok())
        .unwrap_or(0)
}

pub(in crate::rlv2) fn zone_has(current: &Value, zone: &str, variation: &str) -> bool {
    current["map"]["zones"][zone]["variation"].array_items()
        .any(|entry| entry.as_str() == Some(variation))
}

fn fusion_number(
    detail: &Record<'_>, current: &Value, zone: &str, prefix: &str, unit: &str,
) -> Option<i64> {
    let mut values = current["map"]["zones"][zone]["variation"].array_items()
        .filter_map(Value::as_str)
        .filter_map(|id| detail.dict_record("FusionData", id))
        .filter_map(|fusion| super::super::difficulty_effects::number_after(fusion.str("FunctionDesc")?, prefix, unit))
        .filter(|amount| *amount > 0);
    let amount = values.next()?;
    values.all(|other| other == amount).then_some(amount)
}

fn award_gold_in_zone(detail: &Record<'_>, current: &Value, zone: &str, amount: i64) -> i64 {
    if amount <= 0 {
        return amount;
    }
    let times = fusion_number(detail, current, zone, "获取的源石锭也变为", "倍").unwrap_or(1);
    amount.saturating_mul(times)
}

// Only newly earned gold reaches this wallet hook. A posted battle receipt
// already has its earning-floor multiplier; bank credits/refunds bypass it.
pub(in crate::rlv2) fn award_gold(pkg: &Package, current: &Value, id: &str, amount: i64) -> i64 {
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

pub(in crate::rlv2) fn move_resources(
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
            Some("rogue_1_hp") => lose_hp(player, count),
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
        lose_hp(player, 1);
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

pub(in crate::rlv2) fn cross_zone(state: &mut PlayerState, player: &mut Value) -> RuleResult {
    if let Some(limit) = crate::ext::ext_get_i64(state, GOLD_ON_ENTRY) {
        let gold = player["property"]["gold"].i64_or_zero();
        player["property"]["gold"] = json!(gold.min(limit));
        crate::ext::ext_remove(state, GOLD_ON_ENTRY)?;
    }
    Ok(())
}

fn active_buffs<'a>(pkg: &'a Package, current: &'a Value) -> impl Iterator<Item = RelicBuff> + 'a {
    let theme = current["game"]["theme"].as_str().unwrap_or(THEME);
    content::inventory_buffs(pkg, current, theme, false)
}

pub(in crate::rlv2) fn relic_modifiers(pkg: &Package, current: &Value, key: &str, item: &str) -> Vec<i64> {
    active_buffs(pkg, current)
        .filter(|buff| buff.key == key && buff.text("id").as_deref() == Some(item))
        .filter_map(|buff| buff.num("up"))
        .map(|multiplier| (multiplier * 100.0).round() as i64)
        .collect()
}

fn append_encore_runes(
    runes: &mut Vec<Value>,
    current: &Value,
    zone: &str,
    stage: &str,
    elite: bool,
    scarlet_heria: bool,
) {
    // 两个效果共用关卡预置的 extra，包含敌人、波次和路线。事件战和首领没有这组动作。
    if elite
        && stage.starts_with("ro1_e_")
        && (scarlet_heria || zone_has(current, zone, "variation_17"))
    {
        runes.push(runes::encode(
            THEME,
            "level_hidden_group_enable",
            &[("key", "extra")],
            &[],
        ));
    }
    if zone_has(current, zone, "variation_14") {
        runes.push(runes::encode(
            THEME,
            "global_buff_normal",
            &[("key", "rogue_1_encore_atk_up_by_time")],
            &[
                ("atk", 0.01),
                ("max_stack_cnt", 50.0),
                ("trig_cnt", 50.0),
                ("interval", 1.0),
                ("first_trigger_interval", 1.0),
            ],
        ));
    }
    if zone_has(current, zone, "variation_8") {
        let prefab = ("key", "rogue_1_encore_damage_pure");
        for (targets, damage) in [
            (&[prefab, ("selector.side", "ally")][..], 50.0),
            (
                &[
                    prefab,
                    ("selector.side", "enemy"),
                    ("selector.boss_option", "not_boss"),
                ][..],
                100.0,
            ),
        ] {
            runes.push(runes::encode(
                THEME,
                "global_buff_normal",
                targets,
                &[
                    ("atk", 0.5),
                    ("attack_speed", 50.0),
                    ("value", damage),
                    ("rogue_1_damage_pure[trigger].interval", 1.0),
                    ("rogue_1_damage_pure[trigger].first_trigger_interval", 1.0),
                ],
            ));
        }
    }
    if zone_has(current, zone, "variation_20") {
        // 此预制体在 ON_OWNER_BORN 给持有者施加冻结，重复部署也会触发。
        for key in ["char_ability_new", "enemy_ability_new"] {
            runes.push(runes::encode(
                THEME,
                key,
                &[("key", "rogue_2_frozen[limited]")],
                &[("freeze", 10.0)],
            ));
        }
    }
}

pub(in crate::rlv2) fn start(
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    detail: &Record<'_>,
    stage: &str,
    battle_id: &str,
    battle: &mut Value,
    now: i64,
) {
    let capsule = drama_id(current);
    let zone = player["cursor"]["zone"].i64_or_zero().to_string();
    let row = stage_row(detail, stage);
    let elite = row.as_ref().and_then(|row| row.i64("IsElite")) == Some(1);
    let active = battle_capsule(capsule, elite);
    if active {
        current["buff"]["capsule"]["active"] = json!(true);
        if capsule == 14 {
            let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(1);
            add_hp(player, "current", -(hp - 1).clamp(0, 5));
        }
        if capsule == 7 {
            let inst = current["troop"]["chars"]
                .as_object()
                .into_iter()
                .flat_map(Map::keys)
                .filter_map(|id| id.parse::<i64>().ok())
                .max()
                .unwrap_or(0)
                .saturating_add(1);
            let candidates: Vec<_> = [
                "char_504_rguard",
                "char_505_rcast",
                "char_506_rmedic",
                "char_507_rsnipe",
                "char_514_rdfend",
            ]
            .into_iter()
            .filter(|id| !super::super::mercenary::in_troop(current, id, false))
            .filter_map(|id| super::super::mercenary::character(pkg, id, inst))
            .collect();
            let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-support|{battle_id}")));
            if let Some(mut character) = draw(&mut rng, candidates) {
                character["type"] = json!("FREE");
                character["upgradeLimited"] = json!(true);
                battle["tmpChar"] = json!([character]);
            }
        }
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-chests|{battle_id}")));
    let slots = row.as_ref().and_then(|row| row.list("VutresProb"));
    let mut count = 0;
    if let Some(slots) = slots {
        for i in 0..slots.len() {
            if let Some(prob) = slots.f64(i) {
                let bonus = if active && capsule == 15 { 2.0 } else { 1.0 };
                count += i64::from(rng_chance(&mut rng, prob * bonus));
            }
        }
    }
    battle["goldTrapCnt"] = json!(count);
    battle["diceRoll"] = json!([]);
    battle["sanity"] = json!(0);
    if let Some(runes) = battle["unKeepBuff"].as_array_mut() {
        let mut push = |key: &str, values: &[(&str, f64)]| {
            runes.push(runes::encode(THEME, key, &[], values));
        };
        if active {
            match capsule {
                1 => push("level_life_point_add", &[("value", 5.0)]),
                6 => push("char_attribute_mul", &[("atk", 0.15), ("max_hp", 0.15)]),
                8 => push("enemy_attribute_mul", &[("move_speed", -0.50)]),
                19 => push("char_attribute_mul", &[("atk", 0.30), ("max_hp", -0.30)]),
                21 => push(
                    "enemy_attribute_mul",
                    &[("max_hp", 1.0), ("move_speed", -0.75)],
                ),
                _ => {}
            }
        }
        if zone_has(current, &zone, "variation_7") {
            push(
                "enemy_attribute_mul",
                &[("atk", 0.1), ("def", 0.1), ("max_hp", 0.1)],
            );
        }
        if zone_has(current, &zone, "variation_9") {
            push("level_char_limit_add", &[("value", -1.0)]);
        }
        if zone_has(current, &zone, "variation_10") {
            push("level_life_point_add", &[("value", 5.0)]);
            push("enemy_attribute_mul", &[("move_speed", 1.0)]);
        }
        if zone_has(current, &zone, "variation_16") {
            push(
                "char_attribute_mul",
                &[("respawn_time", 1.0), ("max_hp", 1.0), ("def", 1.0)],
            );
        }
        let effects = difficulty_effects::current(pkg, current);
        let mut difficulty = runes::Runes::new(THEME);
        if effects.enabled("elite.hp") {
            difficulty.targeted("enemy_max_hp_down",&[("max_hp",1.0+effects.fraction("elite.hp"))],
                &[("selector.enemy_level_type","ELITE|BOSS")]);
        }
        if (elite || row.as_ref().and_then(|row|row.i64("IsBoss"))==Some(1)) && effects.enabled("emergency.atkHp") {
            let scale=1.0+effects.fraction("emergency.atkHp");
            difficulty.global("enemy_atk_down",&[("atk",scale)]);
            difficulty.global("enemy_max_hp_down",&[("max_hp",scale)]);
        }
        runes.extend(difficulty.entries);
        append_encore_runes(runes, current, &zone, stage, elite, active && capsule == 20);
    }
}

#[derive(Default)]
pub(in crate::rlv2) struct BattleEffects {
    pub capsule: i64,
    pub boxes: i64,
    pub shield_loss: i64,
    pub hp_loss: i64,
    pub lethal: bool,
    pub hp_reward: i64,
}

pub(in crate::rlv2) fn finish(
    state: &mut PlayerState,
    player: &mut Value,
    battle: &Value,
    snapshot: &Value,
    outcome: &BattleOutcome,
    victory: bool,
) -> RuleResult<BattleEffects> {
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let zone = player["cursor"]["zone"].i64_or_zero().to_string();
    let mut effects = BattleEffects::default();
    let capsule = drama_id(&current);
    if current["buff"]["capsule"]["active"] == true && battle_capsule(capsule, true) {
        state.set_value(&["rlv2", "current", "buff", "capsule"], Value::Null)?;
        effects.capsule = capsule;
    }
    if outcome.give_up || outcome.interrupt {
        return Ok(effects);
    }
    if let Some(left) = outcome.hp_left {
        let life = crate::rlv2::battle::damage::Life::at_start(snapshot, player);
        let (current_hp, shield) = (life.hp, life.shield);
        let temp_hp = snapshot["baseline"].get("temporary").unwrap_or(&current["buff"]["tmpHP"]).i64_or_zero().max(0);
        let permanent = current_hp.saturating_add(shield);
        if left < permanent.saturating_add(temp_hp) {
            let loss = permanent.saturating_sub(left).max(0);
            effects.shield_loss = loss.min(shield);
            let base_loss = loss - effects.shield_loss;
            effects.hp_loss = if zone_has(&current, &zone, "variation_6") {
                base_loss.saturating_mul(2).min(current_hp)
            } else {
                base_loss
            };
            add_property_i64(player, "shield", -effects.shield_loss);
            add_hp(player, "current", -effects.hp_loss);
            effects.lethal = effects.hp_loss >= current_hp;
            if zone_has(&current, &zone, "variation_18") {
                let gold = player["property"]["gold"].i64_or_zero().max(0);
                add_property_i64(player, "gold", -effects.hp_loss.min(gold));
            }
        }
    }
    if victory && !effects.lethal {
        let spawned = battle["goldTrapCnt"].i64_or_zero().max(0);
        effects.boxes = spawned.saturating_sub(outcome.rogue_1().map_or(0, |f| f.boxes_taken)).max(0);
        run_counter_add(state, &["protectBox"], effects.boxes);
        if effects.capsule == 14 {
            effects.hp_reward = 10;
            add_hp(player, "current", effects.hp_reward);
        }
    }
    Ok(effects)
}

pub(in crate::rlv2) fn reward(rewards: &mut Vec<Value>, id: &str, count: i64, extra: bool) {
    let mut row = json!({
        "index": rewards.len(), "done": 0,
        "items": [{ "sub": 0, "id": id, "count": count }],
    });
    if extra {
        row["exDrop"] = json!(1);
    }
    rewards.push(row);
}

pub(in crate::rlv2) fn base_rewards(
    stage: &str,
    zone: i64,
    node_type: i64,
    perfect: bool,
) -> Option<(i64, i64)> {
    const NORMAL: [(i64, i64, i64); 6] = [
        (10, 12, 3),
        (12, 14, 3),
        (16, 19, 3),
        (20, 24, 4),
        (25, 30, 4),
        (25, 30, 4),
    ];
    const ELITE: [(i64, i64, i64); 6] = [
        (12, 14, 4),
        (18, 21, 4),
        (24, 28, 5),
        (30, 36, 5),
        (38, 45, 6),
        (45, 54, 6),
    ];
    let floor = usize::try_from(zone.checked_sub(1)?).ok()?;
    let (exp, perfect_exp, gold) = match stage {
        "ro1_t_1" => (3, 3, 1),
        "ro1_t_2" => (6, 7, 2),
        "ro1_t_3" => (7, 8, 3),
        "ro1_t_4" => (9, 10, 5),
        "ro1_ev_1" => (40, 48, 10),
        "ro1_ev_2" | "ro1_ev_4" => (24, 28, 5),
        "ro1_ev_3" | "ro1_ev_5" => (32, 38, 7),
        _ => match node_type {
            1 => *NORMAL.get(floor)?,
            2 => *ELITE.get(floor)?,
            4 if zone == 5 => (50, 60, 7),
            4 => (32, 38, 6),
            32 if stage.starts_with("ro1_e_1_") => ELITE[0],
            _ => return None,
        },
    };
    Some((if perfect { perfect_exp } else { exp }, gold))
}

fn apply_percentages(base: f64, bonuses: &[i64]) -> f64 {
    bonuses.iter().fold(base, |value, &bonus| value * (1.0 + bonus as f64 / 100.0))
}

pub(in crate::rlv2) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    snapshot: &Value,
    effects: &BattleEffects,
    node_type: i64,
    zone_end: bool,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let stage = snapshot["stage"].str_or_empty();
    let battle_id = crate::rlv2::battle::setup::reward_subject(snapshot);
    let zone = snapshot["zone"].as_i64().unwrap_or(1);
    let zone_key = zone.to_string();
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let elite = node_type == 2;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-reward|{battle_id}")));
    let mut rewards = Vec::new();
    if let Some((_, base_gold)) = base_rewards(stage, zone, node_type, false) {
        let mut bonuses = relic_modifiers(pkg, &current, "up_reward", GOLD);
        if effects.capsule == 2 {
            bonuses.push(50);
        }
        let gold = apply_percentages(base_gold as f64, &bonuses).round().max(0.0) as i64;
        reward(&mut rewards, GOLD, award_gold_in_zone(detail, &current, &zone_key, gold), false);
        if effects.boxes > 0 {
            let box_value = if effects.capsule == 15 { 6 } else { 1 };
            reward(
                &mut rewards,
                GOLD,
                award_gold_in_zone(detail, &current, &zone_key, effects.boxes.saturating_mul(box_value)),
                true,
            );
        }
        if !zone_end && !zone_has(&current, &zone_key, "variation_2") {
            if let Some((id, scarlet)) = roll_capsule(pkg, detail, &current, snapshot, stage, elite, &mut rng) {
                // 领取前用同类占位图标隐藏实际剧目，实际 ID 只保存在服务端。
                let public_id = if scarlet {
                    "rogue_1_capsule_14"
                } else {
                    "rogue_1_capsule_1"
                };
                let index = rewards.len().to_string();
                reward(&mut rewards, public_id, 1, false);
                rewards.last_mut().expect("reward appended")["items"][0]["_actual_id"] =
                    json!("1234");
                crate::ext::ext_set(state, &["rlv2", "run", "dramaRewards", &index], json!(id))?;
            }
        }
        for _ in 0..(i64::from(elite || node_type == 4)
            + i64::from(effects.capsule == 20 || (effects.capsule == 16 && effects.hp_loss > 0)))
        {
            let pool = relic_candidates(state, detail, &current, false);
            if let Some(&id) = pool.get(rng_below(&mut rng, pool.len())) {
                let index = rewards.len();
                let mut items = vec![json!({"id":id,"count":1,"sub":0})];
                let mut extras = SeededRng::new(seed(now, THEME, &format!("clover|{battle_id}|{index}")));
                crate::rlv2::battle::extend_collectible_choices(pkg, &current, &mut items, pool, None, &mut extras);
                rewards.push(json!({"index":index,"done":0,"items":items}));
            }
        }
        if node_type & 7 != 0 {
            super::super::battle_reward::append_recruit_ticket_rewards(
                state,
                pkg,
                detail,
                THEME,
                now,
                battle_id,
                &mut rewards,
            )?;
        }
    }
    super::super::rogue_1_endings::battle_rewards(&current, stage, zone, &mut rewards);
    Ok(rewards)
}

fn roll_capsule<'a>(
    pkg: &Package,
    detail: &Record<'a>,
    current: &Value,
    snapshot: &Value,
    stage: &str,
    elite: bool,
    rng: &mut SeededRng,
) -> Option<(&'a str, bool)> {
    let row = stage_row(detail, stage)?;
    let scarlet = elite && super::super::difficulty_effects::current(pkg, current).enabled("drama.scarlet");
    let chance = row.f32(if scarlet { "RedCapsuleProb" } else { "CapsuleProb" })?;
    if !rng_chance(rng, f64::from(chance)) {
        return None;
    }
    let zone = snapshot["zone"].as_i64()?.to_string();
    let nodes = current["map"]["zones"][&zone]["nodes"].as_object()?;
    let start = snapshot["node"].as_str()?.to_owned();
    let mut reachable = std::collections::BTreeSet::from([start.clone()]);
    let mut next = vec![start];
    let mut mask = 0;
    while let Some(index) = next.pop() {
        let node = some_or!(nodes.get(&index), continue);
        for edge in node["next"].array_items() {
            let x = edge["x"].as_i64().unwrap_or(-1);
            let y = edge["y"].as_i64().unwrap_or(-1);
            let target = (x * 100 + y).to_string();
            if reachable.insert(target.clone()) {
                mask |= nodes.get(&target).and_then(|node| node.field_i64("type")).unwrap_or(0);
                next.push(target);
            }
        }
    }
    let rows = key_values(detail.list("CapsuleDict"))
        .filter_map(|(id, row)| {
            let index = id.strip_prefix(CAPSULE_PREFIX)?.parse::<i64>().ok()?;
            let effect = row.i64("MaskType")?;
            ((index >= SCARLET_FIRST) == scarlet && effect & mask != 0).then_some(id)
        })
        .collect();
    draw(rng, rows).map(|id| (id, scarlet))
}

pub(in crate::rlv2) fn random_relic(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    rng: &mut SeededRng,
    rare: bool,
) -> Option<String> {
    draw(rng, relic_candidates(state, detail, current, rare)).map(str::to_owned)
}

fn relic_candidates<'a>(
    state: &mut PlayerState, detail: &Record<'a>, current: &Value, rare: bool,
) -> Vec<&'a str> {
    let mut pool = Vec::new();
    for (id, item) in key_values(detail.list("Items")) {
        if item.i64("Type") != Some(9)
            || !(2..=4).contains(&item.i64_or_zero("Rarity"))
            || (rare && item.i64("Rarity") != Some(4))
            || id.contains("_boss_")
            || super::super::rogue_1_endings::route_item(id)
            || has_relic(current, id)
        {
            continue;
        }
        let path = ["rlv2", "outer", THEME, "collect", "relic", id, "state"];
        if !relic_unlocked(state.get_i64(&path), item.str("UnlockCondDesc")) {
            continue;
        }
        pool.push(id);
    }
    pool
}

pub(in crate::rlv2) fn relic_unlocked(state: Option<i64>, unlock_desc: Option<&str>) -> bool {
    state.map_or_else(|| unlock_desc.is_none_or(str::is_empty), |state| state >= 1)
}

pub(in crate::rlv2) fn record_collection(
    state: &mut PlayerState,
    branch: &str,
    list: &str,
    id: &str,
) -> RuleResult<usize> {
    state.set_value(
        &["rlv2", "outer", THEME, "collect", branch, id],
        json!({"state": 2, "progress": null}),
    )?;
    let path = ["rlv2", "run", list];
    let mut ids = crate::ext::ext_get(state, &path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    ids.push(json!(id));
    let len = ids.len();
    crate::ext::ext_set(state, &path, Value::Array(ids))?;
    Ok(len)
}

const SHOP_DRAMA: &[&str] = &["rlv2", "run", "shopDrama"];

pub(in crate::rlv2) fn enter_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    detail: &Record<'_>,
    shop: &mut Value,
    now: i64,
    event: i64,
) -> RuleResult {
    let event_id = format!("e_{event}");
    let capsule = drama_id(current);
    if matches!(capsule, 4 | 11 | 17 | 24) {
        current["buff"]["capsule"]["active"] = json!(true);
        crate::ext::ext_set(state, SHOP_DRAMA, json!({"event": event_id, "bought": 0}))?;
    }
    reprice(pkg, detail, current, shop, capsule, now, &event_id, 0);
    Ok(())
}

fn reprice(
    pkg: &Package, detail: &Record<'_>, current: &Value, shop: &mut Value,
    capsule: i64, now: i64, event: &str, bought: i64,
) {
    let gold = super::super::shop::shop_gold_id(detail, THEME);
    let discount = relic_modifiers(pkg, current, "shop_discount", &gold);
    let zone = current["player"]["cursor"]["zone"].i64_or_zero().to_string();
    let surcharge = fusion_number(detail, current, &zone, "商店的定价+", "%").unwrap_or(0);
    if discount.is_empty() && surcharge == 0 && !matches!(capsule, 11 | 24) {
        return;
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-prices|{event}|{bought}")));
    for good in shop["goods"].as_array_mut().into_iter().flatten() {
        let percent = match capsule {
            11 => 50,
            24 => 10 + rng_below(&mut rng, 141) as i64,
            _ => 100,
        };
        if good["priceId"].as_str() != Some(gold.as_str()) || good["count"].i64_or_zero() <= 0 {
            continue;
        }
        let Some(base) = good["origCost"].as_i64() else { continue };
        // 当店取得铁锤后从货位原价重算，避免重复叠加上次结账的剧目折扣。
        let shelf = (base as f64 * good["_retainDiscount"].as_f64().unwrap_or(1.0)).ceil();
        let cost = (apply_percentages(shelf, &discount) * (1.0 + surcharge as f64 / 100.0))
            .ceil().max(0.0) as i64;
        let price = cost.saturating_mul(percent).saturating_add(99) / 100;
        good["priceCount"] = json!(price);
        good["displayPriceChg"] = json!(price != base);
    }
}

pub(in crate::rlv2) fn shop_purchase(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    event: &str,
    now: i64,
) -> RuleResult {
    let Some(mut status) = crate::ext::ext_get(state, SHOP_DRAMA)
        .filter(|status| status["event"].as_str() == Some(event))
    else {
        reprice(pkg, detail, current, shop, 0, now, event, 0);
        return Ok(());
    };
    let bought = status["bought"].i64_or_zero() + 1;
    status["bought"] = json!(bought);
    crate::ext::ext_set(state, SHOP_DRAMA, status)?;
    let capsule = drama_id(current);
    if capsule == 4 && bought == 1 || capsule == 17 && bought == 2 {
        let mut rng = SeededRng::new(crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Shop, &["rogue_1/first-purchase-gift"])?);
        if let Some(id) = random_relic(state, detail, current, &mut rng, capsule == 17) {
            RunRewards::new(pkg, THEME, detail, now).give(state, player, current, &id, 1)?;
        }
        leave_shop(state, current, event)?;
    }
    reprice(pkg, detail, current, shop, capsule, now, event, bought);
    Ok(())
}

pub(in crate::rlv2) fn leave_shop(
    state: &mut PlayerState,
    current: &mut Value,
    event: &str,
) -> RuleResult {
    if crate::ext::ext_get(state, SHOP_DRAMA)
        .is_some_and(|status| status["event"].as_str() == Some(event))
    {
        current["buff"]["capsule"] = Value::Null;
        crate::ext::ext_remove(state, SHOP_DRAMA)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn node_enter(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    node_type: i64,
    first_visit: bool,
    now: i64,
    _event: i64,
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
            let mut rng = SeededRng::new(crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Mechanism, &["rogue_1/incident", &zone.to_string()])?);
            if rng_chance(&mut rng, 0.5) {
                if capsule == 22 {
                    if let Some(id) = random_relic(state, detail, current, &mut rng, false) {
                        more.push((id, 1));
                    }
                } else {
                    more.push((GOLD.to_owned(), 10));
                }
            } else {
                lose_hp(&mut player, 1);
                retain = true;
            }
        }
        (16, 5 | 12) | (128, 13) => {
            current["buff"]["capsule"]["active"] = json!(true);
            return Ok(());
        }
        (16, 18) => {
            lose_hp(&mut player, 2);
            retain = true;
        }
        (16, 25) => {
            let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(1);
            let gold = player["property"]["gold"].i64_or_zero();
            lose_hp(&mut player, hp / 2);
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

fn lose_hp(player: &mut Value, amount: i64) {
    let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(1);
    add_hp(player, "current", -amount.min(hp.saturating_sub(1).max(0)));
}

fn scarlet_rest_tickets(detail: &Record<'_>) -> Vec<String> {
    item_pool(detail, THEME, "ticket").into_iter()
        .filter(|id| id.ends_with("_red") && detail.dict_record("RecruitTickets", id)
            .and_then(|row| row.list("ExtraFreeRarity")).and_then(|row| row.i64(0)) == Some(5))
        .collect()
}

/// Charge and entry are one landing transaction. The existing recruit queue
/// prepends the ticket ahead of, rather than replacing, the safe-room scene.
pub(in crate::rlv2) fn grant_scarlet_rest_ticket(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    kind: i64,
    now: i64,
    _event: &str,
) -> RuleResult {
    if kind != EV_REST || drama_id(current) != 18 || current["buff"]["capsule"]["active"] != true {
        return Ok(());
    }
    let mut rng = SeededRng::new(crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Reward, &["rogue_1/rest-ticket", &kind.to_string()])?);
    let id = draw(&mut rng, scarlet_rest_tickets(detail))
        .or_internal("原包缺少猩红梦中奇缘的高级招募券")?;
    let mut player = current["player"].clone();
    RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, 1)?;
    current["player"] = player;
    current["buff"]["capsule"] = Value::Null;
    Ok(())
}

pub(in crate::rlv2) fn scene_rewards(
    detail: &Record<'_>,
    current: &mut Value,
    node_type: i64,
    deterministic: &mut Vec<(String, i64)>,
    additional: &mut [Value],
    reward_draw: u64,
) {
    let capsule = drama_id(current);
    if current["buff"]["capsule"]["active"].as_bool() != Some(true) {
        return;
    }
    match (node_type, capsule) {
        (16, 5 | 18) => {
            let mut rng = SeededRng::new(reward_draw);
            let tickets = if capsule == 18 {
                // Existing pending rest scenes may already have paid the HP.
                scarlet_rest_tickets(detail)
            } else {
                item_pool(detail, THEME, "ticket").into_iter()
                    .filter(|id| id.rsplit_once('_').is_some_and(|(_, suffix)| {
                        matches!(suffix,
                            "pioneer" | "warrior" | "tank" | "sniper" | "caster"
                            | "support" | "medic" | "special" | "5star")
                    }))
                    .collect()
            };
            if let Some(id) = draw(&mut rng, tickets) {
                deterministic.push((id, 1));
            }
        }
        (16, 12 | 25) => {
            let multiplier = if capsule == 12 { 2 } else { 3 };
            for (_, count) in deterministic {
                if *count > 0 {
                    *count = count.saturating_mul(multiplier);
                }
            }
            for item in additional {
                if let Some(count) = item["count"].as_i64().filter(|count| *count > 0) {
                    item["count"] = json!(count.saturating_mul(multiplier));
                }
            }
        }
        (128, 13 | 26) => {}
        _ => return,
    }
    current["buff"]["capsule"] = Value::Null;
}

const CARNIVAL_RECEIPT: &[&str] = &["rlv2", "run", "castleCarnival"];

pub(in crate::rlv2) fn start_carnival(
    state: &mut PlayerState, current: &Value, zone: i64, node: &str, kind: i64,
) -> RuleResult {
    if kind == 128 && drama_id(current) == 26 {
        crate::ext::ext_set(state, CARNIVAL_RECEIPT, json!({
            "zone": zone.to_string(), "node": node, "gold": 0, "hp": 0, "hope": 0, "claimed": false,
        })).map(|_| ())
    } else {
        crate::ext::ext_remove(state, CARNIVAL_RECEIPT).map(|_| ())
    }
}

fn carnival_receipt(state: &mut PlayerState, current: &Value) -> Option<Value> {
    let cursor = super::super::choice::cursor_node(current)?;
    let receipt = crate::ext::ext_get(state, CARNIVAL_RECEIPT)?;
    (receipt.field_str("zone") == Some(cursor.zone_key.as_str())
        && receipt.field_str("node") == Some(cursor.index.as_str())).then_some(receipt)
}

pub(in crate::rlv2) fn carnival_active(state: &mut PlayerState, current: &Value) -> bool {
    carnival_receipt(state, current).is_some_and(|row| row.field_bool("claimed") != Some(true))
}

pub(in crate::rlv2) fn carnival_record_payment(
    state: &mut PlayerState, current: &Value, before: &Value, after: &Value,
) -> RuleResult {
    let Some(mut receipt) = carnival_receipt(state, current)
        .filter(|row| row.field_bool("claimed") != Some(true)) else { return Ok(()); };
    for (key, path) in [("gold", "/gold"), ("hp", "/hp/current")] {
        let (Some(a), Some(b)) = (
            before.pointer(path).and_then(Value::as_i64), after.pointer(path).and_then(Value::as_i64),
        ) else { continue; };
        let paid = a.saturating_sub(b);
        if paid > 0 {
            common::increment(&mut receipt[key], paid);
        }
    }
    // Hope can be charged either against cost or against the maximum.
    let available = |property: &Value| -> Option<i64> {
        let hope = property.get("population")?;
        Some(hope.field_i64("max")?.saturating_sub(hope.field_i64("cost")?).max(0))
    };
    if let (Some(a), Some(b)) = (available(before), available(after)) {
        common::increment(&mut receipt["hope"], a.saturating_sub(b).max(0));
    }
    crate::ext::ext_set(state, CARNIVAL_RECEIPT, receipt).map(|_| ())
}

/// Returns whether the selected native row is a refund command, not a grant
/// of the invisible feature item. Legacy pending scenes have no recoverable
/// receipt for prior choices and may leave without inventing a balance.
pub(in crate::rlv2) fn carnival_redeem(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value, player: &mut Value,
    choice: &str,
) -> RuleResult<bool> {
    let Some(row) = detail.dict_record("Choices", choice) else { return Ok(false); };
    let is_refund = row.table("DisplayData").and_then(|data| data.nonempty_str("ItemId"))
        .and_then(|id| relic_buffs(pkg, THEME, id))
        .is_some_and(|buffs| buffs.iter().any(|buff| buff.key == "immediate_reward_node_cost"));
    if !is_refund { return Ok(false); }
    let Some(mut receipt) = carnival_receipt(state, current)
        .filter(|row| row.field_bool("claimed") != Some(true)) else { return Ok(true); };
    match row.nonempty_str("Description") {
        Some("获得消耗的所有源石锭") => {
            add_property_i64(player, "gold", receipt["gold"].i64_or_zero());
        }
        Some("获得消耗的所有目标生命") => {
            add_hp(player, "current", receipt["hp"].i64_or_zero());
            clamp_hp_current(player);
        }
        Some("获得消耗的所有希望及等量上限") => {
            // Available hope is max - cost. Increasing max restores the same
            // amount of available hope; also lowering cost would refund twice.
            if let Some(max) = player.pointer_mut("/property/population/max") {
                common::increment(max, receipt["hope"].i64_or_zero());
            }
        }
        _ => return Err(RuleError::internal("原包幕间余兴返还的资源类型不明确")),
    }
    receipt["claimed"] = json!(true);
    crate::ext::ext_set(state, CARNIVAL_RECEIPT, receipt)?;
    Ok(true)
}
