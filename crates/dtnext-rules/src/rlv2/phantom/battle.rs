use super::super::*;

const THEME: &str = "rogue_1";
const CAPSULE_PREFIX: &str = "rogue_1_capsule_";
const GOLD: &str = "rogue_1_gold";
const SCARLET_FIRST: i64 = 14;
const SCARLET_GRADE: i64 = 6;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PhantomBattleFacts {
    pub boxes_taken: i64,
    pub hp_left: Option<i64>,
}

pub(in crate::rlv2) fn report(pkg: &Package, report: &Value) -> PhantomBattleFacts {
    let stats = &report["battleData"]["stats"];
    let info = &stats["extraBattleInfo"];
    let boxes_taken = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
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
    PhantomBattleFacts {
        boxes_taken,
        hp_left: stats["leftHp"].as_i64().filter(|hp| *hp >= 0),
    }
}

fn stage_row<'a>(detail: &Record<'a>, stage: &str) -> Option<Record<'a>> {
    let stages = detail.list("Stages")?;
    stages.records()
        .find_map(|entry| {
            (entry.str("Key") == Some(stage))
                .then(|| entry.table("Value"))
                .flatten()
        })
}

pub(in crate::rlv2) fn drama_id(current: &Value) -> i64 {
    current["buff"]["capsule"]["id"]
        .as_str()
        .and_then(|id| id.strip_prefix(CAPSULE_PREFIX))
        .and_then(|id| id.parse().ok())
        .unwrap_or(0)
}

pub(in crate::rlv2) fn zone_has(current: &Value, zone: &str, variation: &str) -> bool {
    current["map"]["zones"][zone]["variation"]
        .as_array()
        .is_some_and(|variations| {
            variations
                .iter()
                .any(|entry| entry.as_str() == Some(variation))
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
) -> Result<(), RuleError> {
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
                let cost = count.min(player["property"]["gold"].as_i64().unwrap_or(0).max(0));
                add_property_i64(player, "gold", -cost);
                run_counter_add(state, &["goldSpent"], cost);
            }
            _ => {}
        }
    }
    let mut gold = 0;
    if zone_has(current, &zone, "variation_5") {
        if crate::ext::ext_get_i64(state, GOLD_ON_ENTRY).is_none() {
            let amount = player["property"]["gold"].as_i64().unwrap_or(0);
            crate::ext::ext_set_i64(state, GOLD_ON_ENTRY, amount)?;
        }
        gold += 1;
    }
    if battle && zone_has(current, &zone, "variation_19") {
        lose_hp(player, 1);
        gold += 2;
    }
    if zone_has(current, &zone, "variation_18") {
        gold *= 2;
    }
    if gold > 0 {
        add_property_i64(player, "gold", gold);
        run_counter_add(state, &["goldGained"], gold);
    }
    Ok(())
}

pub(in crate::rlv2) fn cross_zone(state: &mut PlayerState, player: &mut Value) -> Result<(), RuleError> {
    if let Some(limit) = crate::ext::ext_get_i64(state, GOLD_ON_ENTRY) {
        let gold = player["property"]["gold"].as_i64().unwrap_or(0);
        player["property"]["gold"] = json!(gold.min(limit));
        crate::ext::ext_remove(state, GOLD_ON_ENTRY)?;
    }
    Ok(())
}

fn active_buffs<'a>(pkg: &'a Package, current: &'a Value) -> impl Iterator<Item = RelicBuff> + 'a {
    let theme = current["game"]["theme"].as_str().unwrap_or(THEME);
    current["inventory"]["relic"].as_object().into_iter().flat_map(Map::values)
        .filter(|row| row["used"].as_bool() != Some(true))
        .filter_map(|row| row["id"].as_str())
        .flat_map(move |id| relic_buffs(pkg, theme, id).into_iter().flatten())
}

pub(in crate::rlv2) fn boss_exp(pkg: &Package, current: &Value) -> Vec<i64> {
    active_buffs(pkg, current)
        .filter(|buff| buff.key == "node_extra_exp" && buff.text("node").as_deref() == Some("BATTLE_BOSS"))
        .filter_map(|buff| buff.num("ratio"))
        .map(|ratio| (ratio * 100.0).round() as i64)
        .collect()
}

pub(in crate::rlv2) fn relic_modifiers(pkg: &Package, current: &Value, key: &str, item: &str) -> Vec<i64> {
    active_buffs(pkg, current)
        .filter(|buff| buff.key == key && buff.text("id").as_deref() == Some(item))
        .filter_map(|buff| buff.num("up"))
        .map(|multiplier| (multiplier * 100.0).round() as i64)
        .collect()
}

fn native_battle_rune(key: &str, strings: &[(&str, &str)], numbers: &[(&str, f64)]) -> Value {
    let blackboard: Vec<_> = strings
        .iter()
        .map(|(key, value)| json!({ "key": key, "value": 0, "valueStr": value }))
        .chain(
            numbers
                .iter()
                .map(|(key, value)| json!({ "key": key, "value": value })),
        )
        .collect();
    json!({ "key": key, "blackboard": blackboard })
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
        runes.push(native_battle_rune(
            "level_hidden_group_enable",
            &[("key", "extra")],
            &[],
        ));
    }
    if zone_has(current, zone, "variation_14") {
        runes.push(native_battle_rune(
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
            runes.push(native_battle_rune(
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
            runes.push(native_battle_rune(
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
    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0).to_string();
    let row = stage_row(detail, stage);
    let elite = row.as_ref().and_then(|row| row.i64("IsElite")) == Some(1);
    let active = matches!(capsule, 1..=3 | 6 | 14..=16 | 19)
        || (elite && matches!(capsule, 7 | 8 | 20 | 21));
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
            if !candidates.is_empty() {
                let mut rng =
                    SeededRng::new(seed(now, THEME, &format!("castle-support|{battle_id}")));
                let index = rng_below(&mut rng, candidates.len());
                let mut character = candidates
                    .into_iter()
                    .nth(index)
                    .expect("nonempty temporary recruit pool");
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
            runes.push(json!({"key": key, "blackboard": values.iter()
                .map(|(key, value)| json!({"key":key,"value":value})).collect::<Vec<_>>() }));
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
    outcome: &BattleOutcome,
    victory: bool,
) -> Result<BattleEffects, RuleError> {
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0).to_string();
    let capsule = if current["buff"]["capsule"]["active"].as_bool() == Some(true) {
        let capsule = drama_id(&current);
        if matches!(capsule, 1..=3 | 6..=8 | 14..=16 | 19..=21) {
            state.set_value(&["rlv2", "current", "buff", "capsule"], Value::Null)?;
            capsule
        } else {
            0
        }
    } else {
        0
    };
    let mut effects = BattleEffects {
        capsule,
        ..Default::default()
    };
    if outcome.give_up || outcome.interrupt {
        return Ok(effects);
    }
    if let Some(left) = outcome.phantom.hp_left {
        let current_hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
        let shield = player["property"]["shield"].as_i64().unwrap_or(0).max(0);
        let temp_hp = current["buff"]["tmpHP"].as_i64().unwrap_or(0).max(0);
        let surviving_permanent = left.min(current_hp.saturating_add(shield));
        let loss = current_hp
            .saturating_add(shield)
            .saturating_sub(surviving_permanent)
            .max(0);
        if left < current_hp.saturating_add(shield).saturating_add(temp_hp) {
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
                let gold = player["property"]["gold"].as_i64().unwrap_or(0).max(0);
                add_property_i64(player, "gold", -effects.hp_loss.min(gold));
            }
        }
    }
    if victory && !effects.lethal {
        let spawned = battle["goldTrapCnt"].as_i64().unwrap_or(0).max(0);
        effects.boxes = spawned.saturating_sub(outcome.phantom.boxes_taken).max(0);
        run_counter_add(state, &["protectBox"], effects.boxes);
        if capsule == 14 {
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

pub(in crate::rlv2) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    snapshot: &Value,
    effects: &BattleEffects,
    node_type: i64,
    zone_end: bool,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let stage = snapshot["stage"].as_str().unwrap_or_default();
    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
    let zone = snapshot["zone"].as_i64().unwrap_or(1);
    let zone_key = zone.to_string();
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let elite = node_type == 2;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-reward|{battle_id}")));
    let mut rewards = Vec::new();
    if let Some((_, base_gold)) = base_rewards(stage, zone, node_type, false) {
        let gold_multiplier = if zone_has(&current, &zone_key, "variation_18") {
            2
        } else {
            1
        };
        let mut bonuses = relic_modifiers(pkg, &current, "up_reward", GOLD);
        if effects.capsule == 2 {
            bonuses.push(50);
        }
        let gold = bonuses
            .into_iter()
            .fold(base_gold as f64, |gold, bonus| {
                gold * (1.0 + bonus as f64 / 100.0)
            })
            .round()
            .max(0.0) as i64;
        reward(
            &mut rewards,
            GOLD,
            gold.saturating_mul(gold_multiplier),
            false,
        );
        if effects.boxes > 0 {
            let box_value = if effects.capsule == 15 { 6 } else { 1 };
            reward(
                &mut rewards,
                GOLD,
                effects.boxes.saturating_mul(box_value * gold_multiplier),
                true,
            );
        }
        if !zone_end && !zone_has(&current, &zone_key, "variation_2") {
            if let Some(id) = roll_capsule(detail, &current, snapshot, stage, elite, &mut rng) {
                let scarlet = id
                    .strip_prefix(CAPSULE_PREFIX)
                    .and_then(|x| x.parse::<i64>().ok())
                    .is_some_and(|index| index >= SCARLET_FIRST);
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
            if let Some(id) = random_relic(state, detail, &current, &mut rng, false) {
                reward(&mut rewards, &id, 1, false);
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
    super::super::phantom_endings::battle_rewards(&current, stage, zone, &mut rewards);
    Ok(rewards)
}

fn roll_capsule(
    detail: &Record<'_>,
    current: &Value,
    snapshot: &Value,
    stage: &str,
    elite: bool,
    rng: &mut SeededRng,
) -> Option<String> {
    let row = stage_row(detail, stage)?;
    let grade = current["game"]["modeGrade"].as_i64().unwrap_or(0);
    let scarlet = grade >= SCARLET_GRADE && elite;
    let chance = if scarlet {
        row.f32("RedCapsuleProb")?
    } else {
        row.f32("CapsuleProb")?
    };
    if !rng_chance(rng, f64::from(chance)) {
        return None;
    }
    let zone = snapshot["zone"].as_i64()?.to_string();
    let nodes = current["map"]["zones"][&zone]["nodes"].as_object()?;
    let mut next = vec![snapshot["node"].as_str()?.to_owned()];
    let mut reachable = std::collections::BTreeSet::new();
    let mut mask = 0;
    while let Some(index) = next.pop() {
        let Some(node) = nodes.get(&index) else {
            continue;
        };
        if let Some(edges) = node["next"].as_array() {
            for edge in edges {
                let target = format!(
                    "{}",
                    edge["x"].as_i64().unwrap_or(-1) * 100 + edge["y"].as_i64().unwrap_or(-1)
                );
                if target != snapshot["node"].as_str().unwrap_or_default()
                    && reachable.insert(target.clone())
                {
                    mask |= nodes
                        .get(&target)
                        .and_then(|node| node["type"].as_i64())
                        .unwrap_or(0);
                    next.push(target);
                }
            }
        }
    }
    let dict = detail.list("CapsuleDict")?;
    let rows: Vec<_> = (0..dict.len())
        .filter_map(|i| {
            let row = dict.table(i)?;
            let id = row.str("Key")?;
            let index = id.strip_prefix(CAPSULE_PREFIX)?.parse::<i64>().ok()?;
            let effect = row.table("Value")?.i64("MaskType")?;
            ((index >= SCARLET_FIRST) == scarlet && effect & mask != 0).then_some(id)
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(rows[rng_below(rng, rows.len())].to_owned())
}

pub(in crate::rlv2) fn random_relic(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    rng: &mut SeededRng,
    rare: bool,
) -> Option<String> {
    let rows = detail.list("Items")?;
    let mut pool = Vec::new();
    for index in 0..rows.len() {
        let Some(row) = rows.table(index) else {
            continue;
        };
        let (Some(id), Some(item)) = (row.str("Key"), row.table("Value")) else {
            continue;
        };
        if item.i64("Type") != Some(9)
            || !(2..=4).contains(&item.i64("Rarity").unwrap_or(0))
            || (rare && item.i64("Rarity") != Some(4))
            || id.contains("_boss_")
            || super::super::phantom_endings::route_item(id)
            || super::super::blackstream_mechanics::has_relic(current, id)
        {
            continue;
        }
        let path = ["rlv2", "outer", THEME, "collect", "relic", id, "state"];
        if !relic_unlocked(state.get_i64(&path), item.str("UnlockCondDesc")) {
            continue;
        }
        pool.push(id);
    }
    (!pool.is_empty()).then(|| pool[rng_below(rng, pool.len())].to_owned())
}

pub(in crate::rlv2) fn relic_unlocked(state: Option<i64>, unlock_desc: Option<&str>) -> bool {
    state.map_or_else(|| unlock_desc.is_none_or(str::is_empty), |state| state >= 1)
}

pub(in crate::rlv2) fn record_collection(
    state: &mut PlayerState,
    branch: &str,
    list: &str,
    id: &str,
) -> Result<usize, RuleError> {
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
) -> Result<(), RuleError> {
    let event_id = format!("e_{event}");
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-shelf|{event_id}")));
    let mut selected = current.clone();
    let gold = super::super::shop::shop_gold_id(detail, THEME);
    let discount = relic_modifiers(pkg, current, "shop_discount", &gold);
    if let Some(goods) = shop["goods"].as_array_mut() {
        goods.retain_mut(|good| {
            if !discount.is_empty() && good["priceId"].as_str() == Some(gold.as_str()) {
                let base = good["priceCount"].as_i64().unwrap_or(0);
                let cost = discount
                    .iter()
                    .fold(base as f64, |base, value| {
                        base * (1.0 + *value as f64 / 100.0)
                    })
                    .ceil()
                    .max(0.0) as i64;
                good["priceCount"] = json!(cost);
                good["displayPriceChg"] = json!(good["origCost"].as_i64() != Some(cost));
            }
            let id = good["itemId"].as_str().unwrap_or_default();
            if !id.starts_with("rogue_1_relic_") {
                return true;
            }
            if let Some(id) = random_relic(state, detail, &selected, &mut rng, false) {
                add_inventory_relic(&mut selected, &id, now);
                good["itemId"] = json!(id);
                true
            } else {
                false
            }
        });
    }
    let capsule = drama_id(current);
    if matches!(capsule, 4 | 11 | 17 | 24) {
        current["buff"]["capsule"]["active"] = json!(true);
        let prices: Vec<_> = shop["goods"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|good| good["priceCount"].as_i64().unwrap_or(0))
            .collect();
        crate::ext::ext_set(
            state,
            SHOP_DRAMA,
            json!({"event": event_id, "bought": 0, "prices": prices}),
        )?;
        reprice(shop, capsule, now, &event_id, 0, &prices);
    }
    Ok(())
}

fn reprice(shop: &mut Value, capsule: i64, now: i64, event: &str, bought: i64, prices: &[i64]) {
    if !matches!(capsule, 11 | 24) {
        return;
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-prices|{event}|{bought}")));
    if let Some(goods) = shop["goods"].as_array_mut() {
        for (good, base) in goods.iter_mut().zip(prices) {
            let percent = if capsule == 11 {
                50
            } else {
                10 + rng_below(&mut rng, 141) as i64
            };
            let price = (base.saturating_mul(percent) + 99) / 100;
            good["priceCount"] = json!(price);
            good["displayPriceChg"] = json!(good["origCost"].as_i64() != Some(price));
        }
    }
}

pub(in crate::rlv2) fn shop_purchase(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    event: &str,
    now: i64,
) -> Result<(), RuleError> {
    let Some(mut status) = crate::ext::ext_get(state, SHOP_DRAMA) else {
        return Ok(());
    };
    if status["event"].as_str() != Some(event) {
        return Ok(());
    }
    let bought = status["bought"].as_i64().unwrap_or(0) + 1;
    status["bought"] = json!(bought);
    let prices: Vec<_> = status["prices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|price| price.as_i64().unwrap_or(0))
        .collect();
    crate::ext::ext_set(state, SHOP_DRAMA, status)?;
    let capsule = drama_id(current);
    reprice(shop, capsule, now, event, bought, &prices);
    if capsule == 4 && bought == 1 || capsule == 17 && bought == 2 {
        let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-shop-gift|{event}")));
        if let Some(id) = random_relic(state, detail, current, &mut rng, capsule == 17) {
            grant_reward_item(
                state,
                pkg,
                THEME,
                detail,
                player,
                current,
                &json!({"id": id, "count": 1}),
                now,
            )?;
        }
        leave_shop(state, current, event)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn leave_shop(
    state: &mut PlayerState,
    current: &mut Value,
    event: &str,
) -> Result<(), RuleError> {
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
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    node_type: i64,
    now: i64,
    event: i64,
) -> Result<(), RuleError> {
    let capsule = drama_id(current);
    let mut player = current["player"].clone();
    move_resources(state, pkg, current, &mut player, zone, false)?;
    current["player"] = player.clone();
    let mut more = Vec::new();
    let mut retain = false;
    match (node_type, capsule) {
        (32, 9) => more.push(("rogue_1_hp".to_owned(), 1)),
        (32, 10) => more.push((GOLD.to_owned(), 3)),
        (32, 22 | 23) => {
            let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-incident|{event}")));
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
            let gold = player["property"]["gold"].as_i64().unwrap_or(0);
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
        grant_reward_item(
            state,
            pkg,
            THEME,
            detail,
            &mut player,
            current,
            &json!({"id": id, "count": count}),
            now,
        )?;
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

pub(in crate::rlv2) fn scene_rewards(
    detail: &Record<'_>,
    current: &mut Value,
    node_type: i64,
    deterministic: &mut Vec<(String, i64)>,
    additional: &mut [Value],
    now: i64,
    event: &str,
) {
    let capsule = drama_id(current);
    if current["buff"]["capsule"]["active"].as_bool() != Some(true) {
        return;
    }
    match (node_type, capsule) {
        (16, 5 | 18) => {
            let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-rest|{event}")));
            let tickets: Vec<_> = item_pool(detail, THEME, "ticket")
                .into_iter()
                .filter(|id| {
                    if capsule == 18 {
                        id.ends_with("_red")
                    } else {
                        id.rsplit_once('_').is_some_and(|(_, suffix)| {
                            matches!(
                                suffix,
                                "pioneer"
                                    | "warrior"
                                    | "tank"
                                    | "sniper"
                                    | "caster"
                                    | "support"
                                    | "medic"
                                    | "special"
                                    | "5star"
                            )
                        })
                    }
                })
                .collect();
            if !tickets.is_empty() {
                deterministic.push((tickets[rng_below(&mut rng, tickets.len())].clone(), 1));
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

pub(in crate::rlv2) fn carnival_refund(player: &mut Value, before: &Value, now: i64, event: &str) {
    let mut rng = SeededRng::new(seed(now, THEME, &format!("castle-carnival|{event}")));
    if !rng_chance(&mut rng, 0.5) {
        return;
    }
    for path in ["/gold", "/hp/current", "/population/cost"] {
        let Some(previous) = before.pointer(path).and_then(Value::as_i64) else {
            continue;
        };
        if let Some(value) = player["property"].pointer_mut(path) {
            let current = value.as_i64().unwrap_or(previous);
            let refund = if path == "/population/cost" {
                previous.min(current)
            } else {
                previous.max(current)
            };
            *value = json!(refund);
        }
    }
}
