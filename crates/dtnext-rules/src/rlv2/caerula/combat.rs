use super::super::*;
use std::collections::BTreeMap;

const THEME: &str = "rogue_2";
const EVOLVED: &str = "rogue_2_mutation_19";
const BOX_TRAPS: [&str; 3] = ["trap_065_normbox", "trap_066_rarebox", "trap_068_badbox"];
const FLOOR_GOLD: &[&str] = &["rlv2", "run", "echoGoldBaseline"];
const EARNED_GOLD: &[&str] = &["rlv2", "run", "goldEarned"];
const FAIL_PROTECTION: &str = "rogue_2_relic_fight_119";
pub(in crate::rlv2) const SURVIVOR_CONTRACT: &str = "rogue_2_relic_fight_158";
pub(in crate::rlv2) const BATTLE_KILL_RELIC: &str = "rogue_2_relic_fight_131";
pub(in crate::rlv2) const BATTLE_KILL_COUNTER: &str = "relic131KillCnt";

pub(in crate::rlv2) fn light(current: &Value) -> i64 {
    current["module"]["san"]["sanity"].as_i64().unwrap_or(100)
}

pub(in crate::rlv2) fn add_light(current: &mut Value, delta: i64) {
    let next = light(current).saturating_add(delta).clamp(0, 100);
    current["module"]["san"]["sanity"] = json!(next);
}

pub(in crate::rlv2) fn on_spend_dice(pkg: &Package, current: &mut Value, spent: i64) {
    let gain: i64 = super::super::caerula_difficulty::held_buffs(pkg, current)
        .filter(|buff| buff.key == "gain_on_dice_roll"
            && buff.text("id").as_deref() == Some("rogue_2_san"))
        .filter_map(|buff| buff.num("count"))
        .map(|count| count as i64)
        .sum();
    if gain > 0 && spent > 0 {
        add_light(current, gain.saturating_mul(spent));
    }
}

pub(in crate::rlv2) fn variation(current: &Value, zone: i64, n: u8) -> bool {
    current["map"]["zones"][zone.to_string()]["variation"]
        .as_array()
        .is_some_and(|ids| {
            ids.iter()
                .any(|id| id.as_str() == Some(&format!("rogue_2_variation_{n}")))
        })
}

pub(in crate::rlv2) fn floor_variations(
    detail: &Record<'_>,
    current: &Value,
    zone: i64,
    map_seed: u64,
) -> Vec<String> {
    if !(2..=5).contains(&zone) {
        return Vec::new();
    }
    let mut rng = SeededRng::new(map_seed);
    let investigation = super::super::caerula_modes::investigation(current);
    let likelihood = 0.1
        + 0.05 * (zone - 2) as f64
        + 0.25 * (1.0 - light(current) as f64 / 100.0)
        + if matches!(investigation, Some(9..=12)) {
            0.20
        } else {
            0.0
        };
    let count = if rng_chance(&mut rng, likelihood) {
        1 + usize::from(rng_chance(&mut rng, likelihood * 0.5))
    } else {
        0
    };
    let Some(variations) = detail.list("VariationData") else {
        return Vec::new();
    };
    let mut ids = (0..variations.len())
        .filter_map(|i| variations.table(i)?.str("Key").map(str::to_owned))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    pick_n(map_seed ^ 0x5b7a, &ids, count)
}

pub(in crate::rlv2) fn variation_runes(current: &Value, zone: i64, runes: &mut Vec<Value>) {
    if variation(current, zone, 2) {
        runes.push(
            json!({"key":"char_attribute_add","blackboard":[{"key":"attack_speed","value":50}]}),
        );
        runes.push(json!({"key":"enemy_attribute_add","blackboard":[{"key":"attack_speed","value":50},{"key":"selector.level_type","valueStr":"NORMAL|ELITE"}]}));
        runes.push(
            json!({"key":"char_attribute_mul","blackboard":[{"key":"heal_received","value":-0.7}]}),
        );
    }
    if variation(current, zone, 5) {
        runes.push(json!({"key":"enemy_attribute_add","blackboard":[{"key":"magic_resistance","value":15}]}));
    }
    if variation(current, zone, 6) {
        runes.push(json!({"key":"enemy_attribute_mul","blackboard":[{"key":"def","value":0.5}]}));
    }
}

pub(in crate::rlv2) fn cross_floor(
    state: &mut PlayerState,
    current: &Value,
    player: &mut Value,
    zone: i64,
) -> Result<(), RuleError> {
    let earned = crate::ext::ext_get_i64(state, EARNED_GOLD).unwrap_or(0);
    if variation(current, zone, 3) {
        let baseline = crate::ext::ext_get_i64(state, FLOOR_GOLD).unwrap_or(0);
        let gold = player["property"]["gold"].as_i64().unwrap_or(0);
        add_property_i64(player, "gold", -earned.saturating_sub(baseline).min(gold));
    }
    crate::ext::ext_set_i64(state, FLOOR_GOLD, earned)?;
    Ok(())
}

pub(in crate::rlv2) fn enter_nonbattle(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    kind: i64,
    now: i64,
) -> Result<(), RuleError> {
    if variation(current, zone, 3) {
        add_property_i64(&mut current["player"], "gold", 3);
        run_counter_add(state, &["goldEarned"], 3);
    }
    if kind == EV_WISH && variation(current, zone, 8) {
        let zone_key = zone.to_string();
        let path = ["rlv2", "run", "echoWish", &zone_key];
        if crate::ext::ext_get_i64(state, &path).unwrap_or(0) == 0 {
            let mut candidates = super::super::caerula_archive::pool(state, detail, current, "relic");
            candidates.retain(|id| !super::super::blackstream_mechanics::has_relic(current, id));
            if let Some(id) = pick_n(
                seed(now, THEME, &format!("echo-wish|{zone}")),
                &candidates,
                1,
            )
            .pop()
            {
                let mut player = current["player"].take();
                super::super::battle_reward::grant_reward_item(
                    state,
                    pkg,
                    THEME,
                    detail,
                    &mut player,
                    current,
                    &json!({"id":id,"count":1}),
                    now,
                )?;
                current["player"] = player;
                crate::ext::ext_set_i64(state, &path, 1)?;
            }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn start_values(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &mut Value,
    stage: &str,
    zone: i64,
    now: i64,
    seq: i64,
) -> (Value, Value) {
    if variation(current, zone, 4) && player["property"]["hp"]["current"].as_i64().unwrap_or(0) > 1
    {
        add_hp(player, "current", -1);
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("combat|{stage}|{seq}")));
    let face = super::super::dice::dice_face_count(
        pkg,
        THEME,
        current["module"]["dice"]["id"].as_str().unwrap_or_default(),
    );
    let extra = super::super::blackstream_mechanics::has_relic(current, "rogue_2_band_18")
        .then_some(15)
        .unwrap_or(0);
    let rolls = (0..1 + extra)
        .map(|_| json!(1 + rng_below(&mut rng, face.max(1) as usize)))
        .collect::<Vec<_>>();
    let mut boxes = Map::new();
    if let Some(rows) = detail.list("Stages") {
        let stage_row = rows.find_by_str("Key", stage)
            .and_then(|row| row.table("Value"));
        if let Some(probs) = stage_row.and_then(|row| row.list("BoxProb")) {
            for (i, trap) in BOX_TRAPS.iter().enumerate() {
                if probs
                    .f32(i)
                    .is_some_and(|prob| rng_chance(&mut rng, f64::from(prob)))
                {
                    boxes.insert((*trap).into(), json!(1));
                }
            }
        }
    }
    (json!(rolls), Value::Object(boxes))
}

#[derive(Default)]
pub(in crate::rlv2) struct PostBattle {
    pub damage: (i64, i64),
    pub hp: i64,
    pub hp_cost: i64,
    pub hope: i64,
    pub gold: i64,
    pub protected: bool,
}

pub(in crate::rlv2) fn finish(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    outcome: &BattleOutcome,
    may_protect: bool,
) -> Result<PostBattle, RuleError> {
    if outcome.interrupt || outcome.give_up {
        return Ok(PostBattle::default());
    }
    let hp = player["property"]["hp"]["current"]
        .as_i64()
        .unwrap_or(0)
        .max(0);
    let shield = player["property"]["shield"].as_i64().unwrap_or(0).max(0);
    let hp_max = player["property"]["hp"]["max"].as_i64().unwrap_or(hp);
    let raw_loss = outcome
        .blackstream_hp_left
        .map_or(0, |left| (hp + shield - left).max(0));
    let loss = raw_loss.saturating_mul(if variation(current, zone, 7) { 2 } else { 1 });
    let shield_loss = loss.min(shield);
    let hp_loss = (loss - shield_loss).min(hp);
    add_property_i64(player, "shield", -shield_loss);
    add_hp(player, "current", -hp_loss);
    let combat_hp = hp - hp_loss;
    let victory = outcome.victory() && combat_hp > 0;
    let perfect = victory && outcome.perfect_after_damage((shield_loss, hp_loss));
    let base_light_loss =
        5 * (i64::from(hp_loss > 0) + i64::from(combat_hp.saturating_mul(2) < hp_max));
    let mut light_scale = 1.0_f64;
    let mut cursed_light_loss = 0;
    let mut light_gain = 0;
    let mut hp_gain = 0;
    let mut hp_cost = 0;
    let mut hope = 0;
    let mut gold = 0;
    let mut dice = 0;
    for buff in super::super::caerula_difficulty::held_buffs(pkg, current) {
        if buff.key == "battle_san_scale" {
            if let Some(scale) = buff.num("scale") {
                let percent = (scale * 100.0).round().clamp(-100.0, 0.0);
                light_scale *= (100.0 + percent) / 100.0;
            }
            continue;
        }
        let count = buff.num("count").unwrap_or(0.0) as i64;
        match (buff.key.as_str(), buff.text("id").as_deref()) {
            ("gain_on_perfect", Some("rogue_2_san")) if perfect => {
                light_gain += count;
            }
            ("battle_extra_reward", Some("rogue_2_san")) if count < 0 => {
                cursed_light_loss -= count;
            }
            ("battle_extra_reward", Some("rogue_2_hp")) if count < 0 => hp_cost -= count,
            ("battle_extra_reward", Some("rogue_2_hp")) => hp_gain += count,
            ("battle_extra_reward", Some("rogue_2_population")) => hope += count,
            ("battle_extra_reward", Some("rogue_2_gold")) => gold += count,
            ("battle_extra_reward", Some("rogue_2_dice")) => dice += count,
            _ => {}
        }
    }
    let light_loss = (base_light_loss as f64 * light_scale).floor() as i64 + cursed_light_loss;
    let light_loss = light_loss * if variation(current, zone, 1) { 2 } else { 1 };
    if light_loss != 0 {
        add_light(current, -light_loss);
    }
    if light_gain != 0 {
        let before = super::super::caerula_commission::resource(player, current);
        add_light(current, light_gain);
        super::super::caerula_commission::resources(player, current, before);
    }

    let protection = if !victory && may_protect {
        failure_protection(pkg, current)
    } else {
        0
    };
    let protected = protection > 0;
    if update_battle_layers(pkg, current, Some(outcome)) || protected {
        state.set_value(
            &["rlv2", "current", "inventory", "relic"],
            current["inventory"]["relic"].clone(),
        )?;
    }

    let protected_hp = combat_hp.saturating_add(protection).min(hp_max);
    let hp_cost = hp_cost.min(protected_hp.saturating_sub(1).max(0));
    let final_hp = if protected_hp > 0 {
        (protected_hp - hp_cost).saturating_add(hp_gain).min(hp_max)
    } else {
        0
    };
    add_hp(player, "current", final_hp - combat_hp);
    if hope != 0 {
        let before = player["property"]["population"]["max"].as_i64().unwrap_or(0);
        player["property"]["population"]["max"] = json!(before.saturating_add(hope));
        run_counter_add(state, &["hopeGained"], hope);
    }
    if gold != 0 {
        add_property_i64(player, "gold", gold);
        run_counter_add(state, &["goldEarned"], gold);
    }
    if dice != 0 {
        let count = current["module"]["dice"]["count"].as_i64().unwrap_or(0);
        current["module"]["dice"]["count"] = json!(count.saturating_add(dice));
    }
    state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    Ok(PostBattle {
        damage: (shield_loss, hp_loss),
        hp: final_hp - combat_hp,
        hp_cost,
        hope,
        gold,
        protected,
    })
}

fn failure_protection(pkg: &Package, current: &mut Value) -> i64 {
    let Some(relic) = current["inventory"]["relic"]
        .as_object_mut()
        .into_iter()
        .flat_map(Map::values_mut)
        .find(|relic| {
            relic["id"].as_str() == Some(FAIL_PROTECTION) && relic["used"].as_bool() != Some(true)
        })
    else {
        return 0;
    };
    let hp = relic_buffs(pkg, THEME, FAIL_PROTECTION)
        .into_iter()
        .flatten()
        .find(|buff| buff.key == "battle_fail_protect")
        .and_then(|buff| buff.num("hp"))
        .unwrap_or(0.0) as i64;
    if hp > 0 {
        relic["used"] = json!(true);
    }
    hp.max(0)
}

pub(in crate::rlv2) fn update_battle_layers(
    pkg: &Package,
    current: &mut Value,
    outcome: Option<&BattleOutcome>,
) -> bool {
    let gold = current["player"]["property"]["gold"].as_i64().unwrap_or(0);
    let Some(relics) = current["inventory"]["relic"].as_object_mut() else {
        return false;
    };
    let mut by_subtype = BTreeMap::<&str, i64>::new();
    if let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) {
        for id in relics.values()
            .filter(|relic| relic["used"].as_bool() != Some(true))
            .filter_map(|relic| relic["id"].as_str())
        {
            let Some(item) = scrap::row(&detail, "Items", id).filter(|item| item.i64("Type") == Some(9)) else {
                continue;
            };
            if let Some(subtype) = item.i64("SubType")
                .and_then(|id| pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType", id))
            {
                *by_subtype.entry(subtype).or_default() += 1;
            }
        }
    }
    let mut changed = false;
    for relic in relics.values_mut().filter(|relic| relic["used"].as_bool() != Some(true)) {
        let Some(id) = relic["id"].as_str() else { continue };
        let before = relic["layer"].as_i64();
        let Some(layer) = relic_buffs(pkg, THEME, id).into_iter().flatten().find_map(|buff| {
            let scale = buff.num("scale").map_or(1, |scale| scale as i64);
            let maximum = buff.num("max").map_or(i64::MAX, |max| max as i64).max(0);
            let layer = match buff.key.as_str() {
                "layer_after_battle_data" => {
                    let gained = outcome.map_or(0, |outcome| match buff.text("suffix").as_deref() {
                        Some(BATTLE_KILL_COUNTER) => outcome.caerula_relic_kills,
                        None => 1,
                        _ => 0,
                    });
                    let initial = buff.num("init").unwrap_or_default() as i64;
                    before.unwrap_or(initial).saturating_add(gained.saturating_mul(scale))
                }
                "layer_relic_owned" => {
                    let categories = buff.text("sub_type")?;
                    categories.split(',').filter_map(|id| by_subtype.get(id.trim())).sum::<i64>()
                        .saturating_mul(scale)
                }
                "layer_char_attribute_add" if buff.text("stack_by_res").as_deref() == Some("rogue_2_gold") => {
                    let cost = (buff.num("stack_by_res_cnt")? as i64).max(1);
                    gold / cost
                }
                _ => return None,
            };
            Some(layer.clamp(0, maximum))
        }) else {
            continue;
        };
        if before != Some(layer) {
            relic["layer"] = json!(layer);
            changed = true;
        }
    }
    changed
}

// PRTS「水月与深蓝之树」作战指挥经验表。藏宝港湾与隐藏层沿用关卡所属层。
pub(in crate::rlv2) fn battle_exp(stage: &str) -> i64 {
    match stage {
        "ro2_t_1" => 3,
        "ro2_t_2" => 5,
        "ro2_t_3" => 7,
        "ro2_t_4" => 9,
        "ro2_t_5" => 15,
        "ro2_ev_1" | "ro2_ev_5" => 20,
        "ro2_ev_2" | "ro2_ev_4" => 14,
        "ro2_ev_3" => 16,
        "ro2_b_1" | "ro2_b_2" | "ro2_b_3" => 32,
        "ro2_b_1_b" | "ro2_b_2_b" | "ro2_b_3_b" => 36,
        "ro2_b_4" | "ro2_b_5" | "ro2_b_8" | "ro2_b_9" | "ro2_b_10" => 50,
        "ro2_b_6" | "ro2_b_7" => 0,
        _ => match stage.rsplit_once('_').map(|(group, _)| group) {
            Some("ro2_n_1") => 10,
            Some("ro2_n_2" | "ro2_e_1") => 12,
            Some("ro2_n_3") => 14,
            Some("ro2_n_4") => 16,
            Some("ro2_n_5" | "ro2_n_6") => 20,
            Some("ro2_e_2") => 18,
            Some("ro2_e_3") => 24,
            Some("ro2_e_4") => 30,
            Some("ro2_e_5" | "ro2_e_6") => 36,
            _ => 0,
        },
    }
}

pub(in crate::rlv2) fn adjust_exp(current: &Value, zone: i64, bonuses: &mut Vec<i64>) {
    if variation(current, zone, 6) {
        bonuses.push(50);
    }
}

fn reward(rewards: &mut Vec<Value>, id: &str, count: i64) {
    if count <= 0 {
        return;
    }
    rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"sub":0,"count":count}]}));
}

pub(in crate::rlv2) fn finish_treasure_roll(
    state: &mut PlayerState,
    event: &str,
    result: &Value,
    pending: &mut [Value],
) -> Result<(), RuleError> {
    let path = ["rlv2", "run", "treasure", event];
    let Some(relic) = crate::ext::ext_get(state, &path) else {
        return Ok(());
    };
    let rewards = pending
        .iter_mut()
        .find(|event| event["type"].as_str() == Some("BATTLE_REWARD"))
        .and_then(|event| event.pointer_mut("/content/battleReward/rewards"))
        .and_then(Value::as_array_mut)
        .ok_or_else(|| RuleError::bad_request("漂流秘匣的战斗奖励已关闭"))?;
    let (id, count) = match relic.as_str().filter(|id| !id.is_empty()) {
        Some(id) if result["diceRoll"].as_i64().unwrap_or(0) >= 5 => (id, 1),
        _ => ("rogue_2_gold", 2),
    };
    let index = rewards
        .iter()
        .filter_map(|reward| reward["index"].as_i64())
        .max()
        .unwrap_or(-1)
        + 1;
    rewards.push(
        json!({"index":index,"items":[{"id":id,"count":count,"sub":0}],"done":0,"additional":1}),
    );
    crate::ext::ext_remove(state, &path)?;
    Ok(())
}

pub(in crate::rlv2) fn wish_rewards(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    chosen: &[Value],
    roll: i64,
    now: i64,
    event: &str,
) -> Vec<Value> {
    let mut rewards = if roll >= 2 {
        chosen.to_vec()
    } else {
        Vec::new()
    };
    if roll >= 6 || roll < 2 {
        let mut pool = super::super::caerula_archive::pool(state, detail, current, "relic");
        pool.retain(|id| {
            !super::super::blackstream_mechanics::has_relic(current, id)
                && !chosen
                    .iter()
                    .any(|reward| reward["id"].as_str() == Some(id))
        });
        if let Some(id) = pick_n(seed(now, THEME, &format!("wish|{event}")), &pool, 1).pop() {
            rewards.push(json!({"id":id,"type":"ITEM","count":1}));
        }
    }
    rewards
}

pub(in crate::rlv2) fn rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    snapshot: &Value,
    node: i64,
    zone: i64,
    now: i64,
    outcome: &BattleOutcome,
) -> Result<Vec<Value>, RuleError> {
    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
    let mut rng = SeededRng::new(seed(now, THEME, battle_id));
    let gold = if node & 4 != 0 {
        5 + rng_below(&mut rng, 2) as i64
    } else if node & 2 != 0 {
        3 + rng_below(&mut rng, 4) as i64
    } else {
        2 + rng_below(&mut rng, 3) as i64
    };
    let mut rewards = Vec::new();
    reward(
        &mut rewards,
        "rogue_2_gold",
        gold * if variation(current, zone, 4) { 2 } else { 1 },
    );
    super::super::battle_reward::append_recruit_ticket_rewards(
        state,
        pkg,
        detail,
        THEME,
        now,
        battle_id,
        &mut rewards,
    )?;
    if variation(current, zone, 5) && rng_chance(&mut rng, 0.3) {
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
    let mut relics = super::super::caerula_archive::pool(state, detail, current, "relic");
    relics.retain(|id| !id.contains("_final_") && !super::super::blackstream_mechanics::has_relic(current, id));
    let extra_rewards = |key: &str| {
        super::super::caerula_difficulty::held_buffs(pkg, current)
            .filter(|buff| buff.key == key)
            .filter_map(|buff| buff.num("count"))
            .map(|count| count as i64)
            .sum::<i64>().clamp(0, 10)
    };
    for _ in 0..extra_rewards("battle_extra_recruit_ticket") {
        super::super::battle_reward::append_recruit_ticket_rewards(
            state, pkg, detail, THEME, now, battle_id, &mut rewards,
        )?;
    }
    if (node & 6 != 0 || rng_chance(&mut rng, 0.30)) && !relics.is_empty() {
        let pick = pick_n(
            seed(now, THEME, &format!("combat-relic|{battle_id}")),
            &relics,
            if node & 6 != 0 { 2 } else { 1 },
        );
        rewards.push(json!({"index":rewards.len(),"done":0,"items":pick.iter().enumerate().map(|(sub,id)| json!({"id":id,"sub":sub,"count":1})).collect::<Vec<_>>()}));
        relics.retain(|id| !pick.contains(id));
    }
    for id in pick_n(
        seed(now, THEME, &format!("extra-combat-relic|{battle_id}")),
        &relics,
        extra_rewards("battle_extra_relic") as usize,
    ) {
        reward(&mut rewards, &id, 1);
    }
    if rng_chance(&mut rng, 0.14)
        && buff_unlocked(
            super::super::caerula_progress::run_development(state).as_ref(),
            "rogue_2_outbuff_2",
        )
    {
        if let Some(id) = relics.get(rng_below(&mut rng, relics.len())) {
            rewards.push(json!({"index":rewards.len(),"done":0,"items":(0..=2).map(|sub| json!({"id":"rogue_2_treasure","sub":sub,"count":1,"_actual_id":id})).collect::<Vec<_>>()}));
        }
    }
    for (id, chance) in [
        ("rogue_2_dice", 0.18),
        ("rogue_2_hp", 0.18),
        ("rogue_2_key", 0.05),
    ] {
        if rng_chance(&mut rng, chance) {
            reward(&mut rewards, id, 1);
        }
    }
    if variation(current, zone, 7) {
        reward(&mut rewards, "rogue_2_hpmax", 1);
    }
    let grade = current["game"]["equivalentGrade"].as_i64().unwrap_or(0);
    if let Some(genes) = current["troop"]["chars"]
        .as_object()
        .filter(|_| grade >= 16)
    {
        let eligible = genes
            .values()
            .filter(|character| mutation(&character["charBuff"]).is_some())
            .count();
        if eligible > 0 && rng_chance(&mut rng, 0.2) {
            reward(
                &mut rewards,
                if eligible > 1 && rng_chance(&mut rng, 0.25) {
                    "rogue_2_bigpill"
                } else {
                    "rogue_2_pill"
                },
                1,
            );
        }
    }
    let box_gold = BOX_TRAPS
        .iter()
        .zip([2, 4, 10])
        .map(|(id, count)| outcome.enemy_kills.get(*id).copied().unwrap_or(0) * count)
        .sum::<i64>();
    if box_gold > 0 {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":"rogue_2_gold","sub":0,"count":box_gold,"exDrop":1}]}));
    }
    Ok(rewards)
}

fn mutation(buff: &Value) -> Option<&str> {
    buff.as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|id| id.starts_with("rogue_2_mutation_") && *id != EVOLVED)
}

pub(in crate::rlv2) fn purify(operator: &mut Value) -> bool {
    let Some(id) = mutation(&operator["charBuff"]).map(str::to_owned) else {
        return false;
    };
    if let Some(buffs) = operator["charBuff"].as_array_mut() {
        buffs.retain(|buff| buff.as_str() != Some(&id));
    }
    true
}

pub(in crate::rlv2) fn purify_candidates(current: &Value) -> Vec<Value> {
    current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, operator)| mutation(&operator["charBuff"]).is_some())
        .enumerate()
        .map(|(i, (inst, operator))| {
            let mut candidate = operator.clone();
            candidate["instId"] = json!(i.to_string());
            candidate["troopInstId"] = json!(inst);
            candidate["population"] = json!(0);
            candidate["isUpgrade"] = json!(false);
            candidate["isCure"] = json!(true);
            candidate
        })
        .collect()
}

pub(in crate::rlv2) fn evolve(current: &mut Value, together: bool, now: i64) {
    let Some(chars) = current["troop"]["chars"].as_object_mut() else {
        return;
    };
    let mut candidates = chars
        .iter()
        .filter(|(_, character)| mutation(&character["charBuff"]).is_some())
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    candidates.sort_unstable();
    if !together {
        candidates = pick_n(seed(now, THEME, "evolution"), &candidates, 1);
    }
    for id in candidates {
        if let Some(character) = chars.get_mut(&id) {
            if let Some(buff) = character["charBuff"].as_array_mut() {
                buff.retain(|entry| {
                    !entry
                        .as_str()
                        .is_some_and(|value| value.starts_with("rogue_2_mutation_"))
                });
                buff.push(json!(EVOLVED));
            }
        }
    }
}

pub(in crate::rlv2) fn upgrade_dice(pkg: &Package, current: &mut Value) {
    let id = current["module"]["dice"]["id"].as_str().unwrap_or_default();
    let Some(config) = pkg
        .record(RLV2_TABLE, "Modules", THEME)
        .and_then(|row| row.table("Dice"))
    else {
        return;
    };
    let next = config.dict_record("Dice", id)
        .and_then(|row| row.str("UpgradeDiceId"));
    if let Some(next) = next.filter(|next| !next.is_empty()) {
        current["module"]["dice"]["id"] = json!(next);
    }
}
