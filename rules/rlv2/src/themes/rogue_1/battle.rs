mod carnival;
pub(crate) mod finish;
mod market;
mod resources;
mod rewards;
pub(crate) mod start;

pub(crate) use carnival::{
    carnival_active, carnival_record_payment, carnival_redeem, start_carnival,
};
pub(crate) use market::{enter_shop, leave_shop, shop_purchase};
pub(crate) use resources::{award_gold, cross_zone, move_resources, node_enter};
pub(crate) use rewards::{
    base_rewards, battle_rewards, grant_scarlet_rest_ticket, random_relic, scene_rewards,
};

use dtnext_rules_core::prelude::*;
use crate::*;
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

pub(crate) fn report(pkg: &Package, report: &Value) -> Rogue1BattleFacts {
    let boxes_taken = pkg.rogue_detail(THEME)
        .and_then(|detail| detail.table("GameConst"))
        .and_then(|consts| consts.str("GoldChestTrapId"))
        .filter(|id| !id.is_empty())
        .map_or(0, |id| battle::facts::first_event_count(report, &format!("SIMPLE,{id},{id}")));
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

pub(crate) fn drama_id(current: &Value) -> i64 {
    current["buff"]["capsule"]["id"]
        .as_str()
        .and_then(|id| id.strip_prefix(CAPSULE_PREFIX))
        .and_then(|id| id.parse().ok())
        .unwrap_or(0)
}

pub(crate) fn zone_has(current: &Value, zone: &str, variation: &str) -> bool {
    current["map"]["zones"][zone]["variation"].array_items()
        .any(|entry| entry.as_str() == Some(variation))
}

fn fusion_number(
    detail: &Record<'_>, current: &Value, zone: &str, prefix: &str, unit: &str,
) -> Option<i64> {
    let mut values = current["map"]["zones"][zone]["variation"].array_items()
        .filter_map(Value::as_str)
        .filter_map(|id| detail.dict_record("FusionData", id))
        .filter_map(|fusion| crate::difficulty_effects::number_after(fusion.str("FunctionDesc")?, prefix, unit))
        .filter(|amount| *amount > 0);
    let amount = values.next()?;
    values.all(|other| other == amount).then_some(amount)
}

fn active_buffs<'a>(pkg: &'a Package, current: &'a Value) -> impl Iterator<Item = RelicBuff> + 'a {
    let theme = current["game"]["theme"].as_str().unwrap_or(THEME);
    content::inventory_buffs(pkg, current, theme, false)
}

pub(crate) fn relic_modifiers(pkg: &Package, current: &Value, key: &str, item: &str) -> Vec<i64> {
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

pub(crate) fn start(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    detail: &Record<'_>,
    stage: &str,
    battle_id: &str,
    battle: &mut Value,
) {
    let capsule = drama_id(current);
    let zone = player["cursor"]["zone"].i64_or_zero().to_string();
    let row = stage_row(detail, stage);
    let elite = row.as_ref().and_then(|row| row.i64("IsElite")) == Some(1);
    let active = battle_capsule(capsule, elite);
    if active {
        current["buff"]["capsule"]["active"] = json!(true);
        if capsule == 14 {
            inventory::spend_hp_keep_one(state, THEME, player, 5);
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
            .filter(|id| !crate::mercenary::in_troop(current, id, false))
            .filter_map(|id| crate::mercenary::character(pkg, id, inst))
            .collect();
            let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("castle-support|{battle_id}")));
            if let Some(mut character) = draw(&mut rng, candidates) {
                character["type"] = json!("FREE");
                character["upgradeLimited"] = json!(true);
                battle["tmpChar"] = json!([character]);
            }
        }
    }
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("castle-chests|{battle_id}")));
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
pub(crate) struct BattleEffects {
    pub capsule: i64,
    pub boxes: i64,
    pub shield_loss: i64,
    pub hp_loss: i64,
    pub lethal: bool,
    pub hp_reward: i64,
}

pub(crate) fn finish(
    state: &mut PlayerState,
    player: &mut Value,
    battle: &Value,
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
        let current_hp = player["property"]["hp"]["current"].i64_or_zero();
        let shield = player["property"]["shield"].i64_or_zero().max(0);
        let temp_hp = current["buff"]["tmpHP"].i64_or_zero().max(0);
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
