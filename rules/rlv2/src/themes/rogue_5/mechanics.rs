mod candles;
mod choices;
mod market;
mod roster;

pub use candles::Rogue5BattleFacts;
pub(crate) use candles::{
    apply_battle_candles, battle_report, BORROW_TICKET, candle_candidates, set_candle,
};
pub(crate) use choices::{
    borrow_candle, candled, change_ending, choice_battle, choice_condition, choice_stage, ended,
    ending_boss_choice, ending_runes, filter_scene, on_story_relic, record_ending, scene,
    show_choice, story_choice_rewards,
};
pub(crate) use market::{
    discount_shop, fixed_relic, is_sky_shop, next_shop_generation, offer_whistle, on_purchase,
    pick_relics, project_refresh_cost, project_sky_shelf, refresh_quote, relic_key, relic_pool,
    reserved_for_shop, save_sky_shop, shop_refresh_limit, SHUTTLE, sky_shop, sky_shop_stock,
    trade_hope, upgrade_shop_relics, WHISTLE,
};
use roster::promote_returning;
pub(crate) use roster::{
    expedition_choice, expedition_spec, final_roster, squad_members, validate_squad,
};

use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::*;
use std::collections::BTreeSet;

const THEME: &str = "rogue_5";

pub(crate) fn random_item_multipliers(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    relic_id: &str,
) -> Vec<(String, i64, i64)> {
    let property = &player["property"];
    let slots = current["inventory"]["relic"].as_object().map_or(0, serde_json::Map::len);
    let mut rng = SeededRng::new(random::keyed(
        state, current, THEME, &format!("item-multiplier|{relic_id}|{slots}"),
    ));
    relic_buffs(pkg, THEME, relic_id)
        .into_iter()
        .flatten()
        .filter(|buff| buff.key == "item_rand_multiply")
        .filter_map(|buff| {
            let ids = buff.text("ids")?;
            let multiplier = buff.num("multiplier")?;
            if !multiplier.is_finite() || multiplier.fract() != 0.0
                || !(2.0..=f64::from(i32::MAX)).contains(&multiplier)
            {
                return None;
            }
            let options: Vec<_> = ids.split(',').map(str::trim)
                .filter_map(|id| {
                    let value = match roguelike_item_type(detail, id) {
                        Some("GOLD") => property["gold"].as_i64()?,
                        Some("SHIELD") => property["shield"].as_i64()?,
                        Some("POPULATION") => property["population"]["max"].as_i64()?
                            .saturating_sub(property["population"]["cost"].as_i64()?),
                        _ => return None,
                    };
                    Some((id, value.max(0)))
                })
                .collect();
            if options.is_empty() {
                return None;
            }
            let (id, value) = options[rng_below(&mut rng, options.len())];
            let multiplier = multiplier as i64;
            let extra = value.saturating_mul(multiplier - 1);
            (extra > 0).then(|| (id.to_owned(), extra, multiplier))
        })
        .collect()
}
pub(crate) const CANDLE: &str = "rogue_5_candle_1";
const INK: &str = "rogue_5_relic_final_3";
const STELE: &str = "rogue_5_relic_final_4";
const SUI_BODY: &str = "enemy_2119_dyshhj_2";
const BODY_HP: &[&str] = &["rlv2", "run", "jiyuanBodyHp"];
const BOARD: &str = "rogue_5_relic_final_2";
const PAINT: &str = "rogue_5_relic_final_1";
const BOX: &str = "rogue_5_relic_final_5";
const SCROLL: &str = "rogue_5_relic_final_6";
const INSTRUMENT: &str = "rogue_5_relic_final_7";
const DOLL: &str = "rogue_5_relic_final_8";
const UNFORGIVEN: &str = "rogue_5_relic_final_9";
const UNCEASING: &str = "rogue_5_relic_final_10";
const UNCEASING_FEATURES: &[&str] = &["rlv2", "run", "jiyuanUnceasing"];
pub(crate) const RECALL_STAGE: &str = "ro5_b_8";
const GUIDED: i64 = 4;
const NON_GUIDED: i64 = 5;
const CAMP: i64 = 524_288;
const DUEL: i64 = 262_144;

pub(crate) fn next_floor(current: &Value, zone: i64) -> i64 {
    if zone == 5 && has_relic(current, SCROLL) {
        7
    } else if ((zone == 5 && !has_relic(current, PAINT)) || matches!(zone, 6 | 7)) && has_relic(current, DOLL) {
        8
    } else {
        zone + 1
    }
}

pub(crate) fn continues(current: &Value, zone: i64) -> bool {
    (zone == 5 && (has_relic(current, PAINT) || has_relic(current, SCROLL)))
        || (matches!(zone, 5..=7) && has_relic(current, DOLL))
}

pub(crate) fn floor_options(state: &mut PlayerState, pkg: &Package) -> crate::map::Rogue5FloorOptions {
    let current = state.get(&["rlv2", "current"]).unwrap_or_default();
    let long_box = has_relic(&current, BOX);
    let map_buffs = crate::buffs::View::new(THEME).with_package(pkg).with_current(&current).phase("map");
    let merchant_paths = map_buffs.iter("map", "must_vert_path_node_type")
        .filter_map(|buff| buff.text("node_type"))
        .any(|types| types.split(',').any(|ty| ty.trim() == "BATTLE_SHOP"));
    let zone_replacements = map_buffs.iter("map", "map_gen_change_zone")
        .filter_map(|buff| Some((buff.text("zone_id_from")?, buff.text("zone_id_to")?)))
        .collect();
    crate::map::Rogue5FloorOptions {
        winding_paths: native_growth::run(state, pkg, THEME, Growth::WindingPaths) > 0,
        merchant_paths,
        expanded: native_growth::run(state, pkg, THEME, Growth::ExpandedMap) > 0,
        long_box,
        zone_replacements,
        expedition: long_box || native_growth::run(state, pkg, THEME, Growth::Expedition) > 0,
        duel: native_growth::run(state, pkg, THEME, Growth::Duel) > 0,
    }
}

pub(crate) fn on_enter(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    zone: i64,
    node_type: i64,
) -> RuleResult {
    if node_type == EV_REST && !crate::portal::is_sky_zone(current, zone) {
        let kits = native_growth::run(state, pkg, THEME, Growth::RestKits);
        if kits == 0 { return Ok(()); }
        const KIT: &str = "rogue_5_divinationkit";
        consumable_add(current, KIT, kits);
        state.set_value(
            &["rlv2", "current", "inventory", "consumable", KIT],
            &current["inventory"]["consumable"][KIT],
        )?;
    }
    Ok(())
}

pub(crate) fn prepare_floor(current: &Value, map: &mut Value, zone: i64) {
    if zone == 5 && has_relic(current, SCROLL) {
        replace_boss(map, zone, "ro5_b_4_b");
    }
}

pub(crate) fn replace_boss(map: &mut Value, zone: i64, stage: &str) -> bool {
    let nodes = some_or!(map["zones"][zone.to_string()]["nodes"].as_object_mut(), return false);
    let Some(node) = nodes.values_mut().find(|node| {
        node["zone_end"].as_bool() == Some(true) && node["type"].as_i64() == Some(4)
    }) else {
        return false;
    };
    node["stage"] = json!(stage);
    true
}

pub(crate) fn duel(stage: &str) -> bool {
    matches!(
        stage,
        "ro5_duel_1" | "ro5_duel_1_b" | "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c"
            | "ro5_duel_3" | "ro5_duel_4"
    )
}

pub(crate) fn trial(stage: &str) -> bool {
    stage.starts_with("ro5_fs_")
}

pub(crate) fn queued_stage(stage: &str) -> bool {
    matches!(
        stage,
        "ro5_dv_5" | RECALL_STAGE
            | "ro5_t_9_a" | "ro5_t_9_b" | "ro5_t_9_c" | "ro5_e_t_9_b" | "ro5_e_t_9_c"
            | "ro5_n_4_1" | "ro5_n_4_2" | "ro5_n_4_3" | "ro5_n_4_4" | "ro5_n_4_5" | "ro5_n_4_6"
    ) || trial(stage) || duel(stage)
}

pub(crate) fn enemy_hp_info(state: &mut PlayerState) -> Value {
    let ratio = crate::ext::ext_get(state, BODY_HP).and_then(|value| value.as_f64());
    match ratio {
        Some(ratio) => json!({SUI_BODY: ratio}),
        None => json!({}),
    }
}

pub(crate) fn settle_stele(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    fled_or_killed: bool,
    hp: Option<f64>,
    now: i64,
) -> RuleResult {
    if !fled_or_killed && hp.is_none() {
        return Ok(());
    }
    let constants = some_or!(detail.table("GameConst"), return Ok(()));
    if constants.str("SpecialTrapId") != Some(SUI_BODY) {
        return Ok(());
    }
    let stele = some_or!(constants.str("TrapRewardRelicId"), return Ok(()));
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
    if has_relic(&current, stele) {
        return Ok(());
    }
    let Some(ink) = current["inventory"]["relic"]
        .as_object()
        .and_then(|relics| {
            relics
                .iter()
                .find(|(_, relic)| relic["id"].as_str() == Some(INK))
                .map(|(key, _)| key.clone())
        })
    else {
        return Ok(());
    };
    if !fled_or_killed {
        if let Some(hp) = hp.filter(|v| v.is_finite() && (0.0..=1.0).contains(v)) {
            crate::ext::ext_set(state, BODY_HP, json!(hp))?;
        }
        return Ok(());
    }
    crate::ext::ext_remove(state, BODY_HP)?;
    gain_exploration_relic(state, pkg, &mut current, THEME, stele, now)?;
    current["inventory"]["relic"]
        .as_object_mut()
        .unwrap()
        .remove(&ink);
    state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &ink])?;
    state.save_part("inventory", current["inventory"].take())?;
    Ok(())
}

pub(crate) fn battle_rewards(
    detail: &Record<'_>,
    stage: &str,
    battle_seed: u64,
    mut rewards: Vec<Value>,
) -> Vec<Value> {
    let reward = |index: usize, id: &str, count: i64| json!({"index": index, "done": 0, "items": [{"id": id, "count": count, "sub": 0}]});
    match stage {
        "ro5_dv_5" => rewards.push(reward(rewards.len(), PAINT, 1)),
        RECALL_STAGE => rewards.push(reward(rewards.len(), DOLL, 1)),
        _ => {}
    }
    if trial(stage) || duel(stage) || matches!(stage, "ro5_dv_5" | RECALL_STAGE) {
        return rewards;
    }
    let mut rng = SeededRng::new(battle_seed);
    let tickets = recruit::profession_tickets(detail, THEME);
    if !tickets.is_empty() {
        rewards.push(reward(rewards.len(), &tickets[rng_below(&mut rng, tickets.len())], 1));
    }
    rewards
}

pub(crate) fn entry_ap(detail: &Record<'_>, feature: &str) -> Option<(String, i64)> {
    if !feature.starts_with("rogue_5_feature_ap_") {
        return None;
    }
    let buff = detail.dict_record("Relics", feature)?.list("Buffs")?
        .find_by_str("Key", "secret_into_reward_once")?;
    let board = buff.list("Blackboard")?;
    let id = board.find_by_str("Key", "id")?.nonempty_str("ValueStr")?;
    let count = board.find_by_str("Key", "count")?.f32("Value")?;
    (count > 0.0 && count.fract() == 0.0).then(|| (id.to_owned(), count as i64))
}

pub(crate) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    now: i64,
) -> RuleResult {
    if has_relic(current, UNCEASING) {
        let zone_id = format!("zone_{zone}");
        let features = crate::ext::ext_get(state, UNCEASING_FEATURES).unwrap_or(Value::Null);
        let mut features = features.as_array().cloned().unwrap_or_default();
        for buff in relic_buffs(pkg, THEME, UNCEASING).unwrap_or_default() {
            if buff.key == "zone_into_reward" && buff.text("zone").as_deref() == Some(zone_id.as_str()) {
                if let Some(id) = buff.text("id").filter(|id| !features.iter().any(|v| v.as_str() == Some(id.as_str()))) {
                    features.push(json!(id));
                }
            }
        }
        crate::ext::ext_set(state, UNCEASING_FEATURES, json!(features))?;
    }
    let orders = current["troop"]["expeditionDetails"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if orders.is_empty() {
        return Ok(());
    }
    let bonuses = rogue_5_copper::active_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == "expedition_extra_pool_reward")
        .collect::<Vec<_>>();
    let mut rewards = Vec::new();
    let mut back = Vec::new();
    for (inst, ty) in orders {
        if !matches!(ty.as_i64(), Some(0 | 2)) && !(zone == 8 && ty.as_i64() == Some(NON_GUIDED)) {
            continue;
        }
        let roll = random::keyed(state, current, THEME, &format!("expedition|{zone}|{inst}"));
        let op = some_or!(current["troop"]["chars"].get_mut(&inst), continue);
        let mut upgraded = false;
        if matches!(ty.as_i64(), Some(0 | 2)) {
            upgraded = promote_returning(state, pkg, op);
            // PRTS《岁的界园志异》先行一步仅列奖励种类，690cf020 未给基础数量，暂估每人 5 锭、2 票。
            let mut tickets = 2i64;
            let kind = if ty == 2 { "CANDLE" } else { "NORMAL" };
            let mut rng = SeededRng::new(roll);
            for buff in &bonuses {
                if buff.text("exped_type").as_deref() != Some(kind) {
                    continue;
                }
                let Some(pool) = buff.text("pool") else { continue };
                let mut parts = pool.split(',');
                if parts.next() != Some("rogue_5_divinationkit") { continue }
                let Some(count) = parts.next().and_then(|v| v.parse::<i64>().ok()) else { continue };
                let Some(chance) = parts.next().and_then(|v| v.parse::<f64>().ok()) else { continue };
                if rng_chance(&mut rng, chance / 100.0) {
                    tickets = tickets.saturating_add(count);
                }
            }
            rewards.push(json!({"id":"rogue_5_gold","count":5,"instId":inst}));
            rewards.push(json!({"id":"rogue_5_divinationkit","count":tickets,"instId":inst}));
        }
        let new_candle = ty.as_i64() == Some(2) && set_candle(op);
        if new_candle && current["game"]["mode"].as_str() == Some("NORMAL") {
            run_counter_add(state, &["candledChars"], 1);
            if let Some(id) = current["troop"]["chars"][&inst]["charId"].as_str() {
                crate::training::candle_acquired(state, id)?;
            }
        }
        current["troop"]["expeditionDetails"]
            .as_object_mut()
            .unwrap()
            .remove(&inst);
        current["troop"]["expedition"]
            .as_array_mut()
            .unwrap()
            .retain(|id| id.as_str() != Some(&inst));
        state.remove_value_with_delta(&["rlv2", "current", "troop", "expeditionDetails", &inst])?;
        back.push(
            json!({"instId": inst, "isUpgrade": upgraded, "isCure": false, "isCandle": new_candle}),
        );
    }
    if !rewards.is_empty() {
        let detail = pkg.rogue_detail(THEME).or_internal("界园内容包缺失")?;
        for reward in &mut rewards {
            let before = player["property"]["gold"].i64_or_zero();
            RunRewards::new(pkg, THEME, &detail, now).item(state, player, current, reward)?;
            if reward["id"] == "rogue_5_gold" {
                reward["count"] = json!(player["property"]["gold"].i64_or_zero() - before);
            }
        }
        state.save_part("inventory", &current["inventory"])?;
    }
    if !back.is_empty() {
        current["troop"]["expeditionReturn"] = json!({"char": back, "rewards": rewards});
        current["troop"]["hasExpeditionReturn"] = json!(true);
        state.save_part("troop", &current["troop"])?;
    }
    Ok(())
}
