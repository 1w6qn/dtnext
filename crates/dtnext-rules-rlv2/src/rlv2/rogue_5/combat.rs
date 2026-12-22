use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::rlv2::runes::Runes;
use super::super::*;

const THEME: &str = "rogue_5";
const GOLD: &str = "rogue_5_gold";
const EXP: &str = "rogue_5_exp";

fn held_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    content::inventory_buffs(pkg, current, THEME, false).collect()
}

pub(in crate::rlv2) fn level_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    previous_level: i64,
    now: i64,
) -> RuleResult {
    let level = player["property"]["level"].as_i64().unwrap_or(previous_level);
    if level <= previous_level {
        return Ok(());
    }
    for buff in held_buffs(pkg, current).into_iter().filter(|buff| buff.key == "player_level_rewards") {
        let threshold = buff.num("level").unwrap_or(0.) as i64;
        if previous_level < threshold && threshold <= level {
            let Some(id) = buff.text("id") else { continue };
            let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
            let count = buff.num("count").unwrap_or(1.) as i64;
            RunRewards::new(pkg, THEME, &detail, now).give(state, player, current, &id, count)?;
        }
    }
    Ok(())
}

fn battle_bonus(buffs: &[RelicBuff], item: &str) -> Vec<i64> {
    buffs
        .iter()
        .filter(|buff| {
            buff.key == "up_reward"
                && buff.text("id").as_deref() == Some(item)
                && buff
                    .text("mask")
                    .is_none_or(|mask| mask.split(',').any(|tag| tag == "battle"))
        })
        .filter_map(|buff| buff.num("up"))
        .map(|ratio| (ratio * 100.0).round() as i64)
        .collect()
}

pub(in crate::rlv2) fn apply_bonus(base: i64, bonuses: &[i64]) -> i64 {
    let amount = bonuses.iter().fold(base as f64, |amount, bonus| {
        amount * (100 + bonus).max(0) as f64 / 100.0
    });
    (amount + 1e-9).floor() as i64
}

pub(in crate::rlv2) fn base_rewards(stage: &str, zone: i64, node_type: i64) -> Option<(i64, i64)> {
    if let Some(id) = stage.strip_prefix("ro5_sv_") {
        return Some(match id.split('_').next() {
            Some("10") => (20, 10),
            Some("11" | "12") => (20, 8),
            _ => (15, 8),
        });
    }
    let elite = node_type & 2 != 0 || stage.starts_with("ro5_e_t_");
    if let Some(id) = stage
        .strip_prefix("ro5_e_t_")
        .or_else(|| stage.strip_prefix("ro5_t_"))
    {
        return Some(match (id, elite) {
            ("1", false) => (10, 2),
            ("2", false) => (12, 2),
            ("2", true) => (38, 6),
            ("10", true) => (25, 2),
            ("3", false) => (13, 3),
            ("4" | "5", false) => (25, 3),
            ("8", true) => (25, 2),
            (_, true) => (36, 5),
            _ => (20, 5),
        });
    }
    match stage {
        "ro5_duel_1" | "ro5_duel_1_b" | "ro5_duel_3" => return Some((13, 3)),
        "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c" | "ro5_duel_4" => return Some((16, 3)),
        "ro5_dv_5" => return Some((22, 3)),
        "ro5_ev_1" => return Some((10, 2)),
        "ro5_ev_2" => return Some((15, 5)),
        super::super::rogue_5_mechanics::RECALL_STAGE => return Some((70, 8)),
        "ro5_b_1" | "ro5_b_2" | "ro5_b_3" => return Some((32, 5)),
        "ro5_b_1_b" | "ro5_b_2_b" | "ro5_b_3_b" => return Some((36, 5)),
        _ => {}
    }
    if super::super::rogue_5_mechanics::trial(stage) {
        return Some((13, 3));
    }
    if stage.starts_with("ro5_b_") {
        return match zone {
            5 => Some((50, 8)),
            6 | 7 => Some((70, 8)),
            _ => None,
        };
    }
    Some(match (zone, elite) {
        (1, false) => (10, 1),
        (1, true) => (12, 2),
        (2, false) => (12, 2),
        (2, true) => (18, 2),
        (3, false) => (13, 2),
        (3, true) => (25, 3),
        (4, false) => (15, 2),
        (4, true) => (30, 3),
        (5, false) => (20, 2),
        (5..=7, true) => (36, 5),
        (6..=7, false) => (20, 5),
        _ => return None,
    })
}

pub(in crate::rlv2) fn exp_bonus(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    stage: &str,
    node_type: i64,
) -> Vec<i64> {
    let active = super::super::rogue_5_copper::active_buffs(pkg, current);
    if active.iter().any(|buff| {
        buff.key == "unlock_system" && buff.text("type").as_deref() == Some("BATTLE_NO_EXP")
    }) {
        return vec![-100];
    }
    use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
    let unlocked = crate::rlv2::development::run_nodes(state, THEME);
    let growth = View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).paid_growth(Phase::AfterBattle);
    let mut bonus = growth.percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", EXP)).collect::<Vec<_>>();
    let relics = held_buffs(pkg, current);
    bonus.extend(battle_bonus(&relics, EXP));
    let drawn = super::super::rogue_5_copper::lucky_counts(pkg, current, None, true);
    for buff in relics {
        if let Some(lucky) = buff
            .text("lucky_level")
            .filter(|_| buff.key == "battle_extra_exp_copper_draw")
        {
            let count = drawn.get(lucky.as_str()).copied().unwrap_or(0);
            bonus.push((buff.num("ratio").unwrap_or(0.0) * 100.0 * count as f64).round() as i64);
        }
    }
    let sky = stage.starts_with("ro5_sv_");
    let (field, kind) = if sky {
        (
            "node_sky",
            if node_type & 2 != 0 {
                "BATTLE_HARD"
            } else {
                "BATTLE"
            },
        )
    } else {
        (
            "node",
            if stage.starts_with("ro5_b_") {
                "BATTLE_BOSS"
            } else if node_type & 2 != 0 {
                "BATTLE_ELITE"
            } else if node_type & 1 != 0 {
                "BATTLE_NORMAL"
            } else {
                ""
            },
        )
    };
    for buff in active {
        if buff.key == "node_extra_exp"
            && buff
                .text(field)
                .is_some_and(|nodes| nodes.split(',').any(|node| node == kind))
        {
            bonus.push((buff.num("ratio").unwrap_or(0.0) * 100.0).round() as i64);
        }
    }
    bonus
}

pub(in crate::rlv2) fn append_gold(pkg: &Package, current: &Value, amount: i64, rewards: &mut Vec<Value>) {
    let count = apply_bonus(amount, &battle_bonus(&held_buffs(pkg, current), GOLD));
    if count > 0 {
        rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": GOLD, "count": count, "sub": 0}]}));
    }
}

pub(in crate::rlv2) fn battle_recovery(
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    earn: &mut Value,
) {
    let relics = held_buffs(pkg, current);
    let coins = super::super::rogue_5_copper::active_buffs(pkg, current);
    let mut hp = 0;
    let mut shield = 0;
    for buff in relics
        .iter()
        .chain(&coins)
        .filter(|buff| buff.key == "battle_extra_reward")
    {
        let count = buff.num("count").unwrap_or(0.0) as i64;
        match buff.text("id").as_deref() {
            Some("rogue_5_hp") => hp += count,
            Some("rogue_5_shield") => shield += count,
            _ => {}
        }
    }
    let old_hp = player["property"]["hp"]["current"].i64_or_zero();
    let max_hp = player["property"]["hp"]["max"].as_i64().unwrap_or(old_hp);
    let hp = (old_hp + hp).clamp(i64::from(old_hp > 0), max_hp.max(old_hp)) - old_hp;
    add_hp(player, "current", hp);
    let shield = super::super::rogue_5_copper::gain_count(pkg, current, "rogue_5_shield", shield);
    add_property_i64(player, "shield", shield);
    for (key, count) in [("hp", hp), ("shield", shield)] {
        earn[key] = json!(earn[key].as_i64().unwrap_or(0) + count);
    }
}

fn change_layers(
    pkg: &Package,
    current: &mut Value,
    effect: &str,
    change: impl Fn(&RelicBuff, i64) -> i64,
) -> bool {
    let items = some_or!(current["inventory"]["relic"].as_object_mut(), return false);
    let mut changed = false;
    for item in items.values_mut() {
        let buffs = some_or!(item["id"].as_str().and_then(|id| relic_buffs(pkg, THEME, id)), continue);
        let buff = some_or!(buffs.iter().find(|buff| buff.key == effect), continue);
        let prev = item["layer"].as_i64().unwrap_or(-1);
        let next = change(buff, prev.max(0)).clamp(0, buff.num("max").unwrap_or(0.0) as i64);
        if prev != next {
            item["layer"] = json!(next);
            changed = true;
        }
    }
    changed
}

pub(in crate::rlv2) fn update_copper_owned(pkg: &Package, current: &mut Value) -> bool {
    let owned = super::super::rogue_5_copper::lucky_counts(pkg, current, None, false);
    change_layers(pkg, current, "layer_copper_owned", |buff, _| {
        buff.text("lucky_level")
            .and_then(|kind| owned.get(kind.as_str()).copied())
            .unwrap_or(0)
    })
}

pub(in crate::rlv2) fn advance_battle_layers(
    state: &mut PlayerState,
    pkg: &Package,
    sky_victory: bool,
    gained_candles: i64,
) -> RuleResult {
    if !sky_victory && gained_candles <= 0 {
        return Ok(());
    }
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
    let mut changed = false;
    if sky_victory {
        changed |= change_layers(pkg, &mut current, "layer_pass_sky_battle", |_, layer| {
            layer + 1
        });
    }
    if gained_candles > 0 {
        changed |= change_layers(pkg, &mut current, "layer_battle_get_candle", |_, layer| {
            layer + gained_candles
        });
    }
    if changed {
        state.set_value(
            &["rlv2", "current", "inventory", "relic"],
            current["inventory"]["relic"].take(),
        )?;
    }
    Ok(())
}

pub(in crate::rlv2) fn confirm_divine_draw(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    draw: &Value,
    now: i64,
) -> RuleResult {
    let slots = some_or!(draw["copper"].as_array(), return Ok(()));
    let lucky = super::super::rogue_5_copper::lucky_counts(pkg, current, Some(slots), false);
    change_layers(pkg, current, "layer_copper_draw", |buff, layer| {
        let matched = buff.text("rule_lucky_level_all").is_some_and(|kind| {
            !slots.is_empty() && lucky.get(kind.as_str()).copied() == Some(slots.len() as i64)
        });
        layer
            + 1
            + if matched {
                buff.num("rule_bonus").unwrap_or(0.0) as i64
            } else {
                0
            }
    });
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let buffs = held_buffs(pkg, current);
    let mut player = current["player"].take();
    for buff in buffs
        .iter()
        .filter(|buff| buff.key == "copper_draw_reward_lucky_level")
    {
        let meets = [("LOW", "low_min"), ("MID", "mid_min"), ("HIGH", "high_min")]
            .into_iter()
            .all(|(kind, key)| {
                lucky.get(kind).copied().unwrap_or(0) >= buff.num(key).unwrap_or(0.0) as i64
            });
        if let Some(id) = buff.text("id").filter(|_| meets) {
            let count = buff.num("count").unwrap_or(0.0) as i64;
            RunRewards::new(pkg, THEME, &detail, now).give(state, &mut player, current, &id, count)?;
        }
    }
    let coins = super::super::rogue_5_copper::newly_drawn_buffs(pkg, current, draw);
    let levels = coins
        .iter()
        .filter(|buff| buff.key == "player_level_up")
        .filter_map(|buff| buff.num("level"))
        .map(|count| count as i64)
        .sum::<i64>();
    if levels > 0 {
        let level = player["property"]["level"].as_i64().unwrap_or(1);
        let max_level = player["property"]["maxLevel"].as_i64().unwrap_or(i64::MAX);
        let target = (level + levels).min(max_level);
        let cost = super::super::battle::player_level_table(&detail)
            .iter()
            .filter(|row| row.level > level && row.level <= target)
            .map(|row| row.exp)
            .sum::<i64>();
        let count = cost - player["property"]["exp"].i64_or_zero();
        if count > 0 {
            RunRewards::new(pkg, THEME, &detail, now).give(state, &mut player, current, &EXP, count)?;
        }
    }
    current["player"] = player;
    Ok(())
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, stage: &str, zone: i64) -> Vec<Value> {
    let grade = current["game"]["equivalentGrade"]
        .as_i64()
        .or_else(|| current["game"]["modeGrade"].as_i64())
        .unwrap_or(0);
    let mode = current["game"]["mode"].as_str().unwrap_or("");
    let effects = if mode == "NORMAL" || grade > 0 {
        difficulty_effects::at(pkg, THEME, "NORMAL", grade)
    } else { difficulty_effects::current(pkg, current) };
    let supplemental = buffs::View::new(THEME).with_package(pkg).with_current(current).at_grade(grade);
    let sky = stage.starts_with("ro5_sv_");
    let last_floor = difficulty_effects::last_main_floor(pkg,THEME);
    let main_zone = if sky {
        current["player"]["trace"].array_items()
            .filter_map(|node| node["zone"].as_i64())
            .filter(|zone| (1..=last_floor).contains(zone))
            .max()
            .unwrap_or(0)
    } else {
        zone.clamp(0, last_floor)
    };
    let local = |key| effects.indexed.then(|| supplemental.amount("battle",key)).flatten().unwrap_or(1.0);
    let floor_atk = (1.0 + effects.fraction("floor.atk")).powi(main_zone as i32);
    let floor_hp = (1.0 + effects.fraction("floor.hp")).powi(main_zone as i32);
    let low = local("rogue_5.lowScale");
    let sky_weak = sky && effects.enabled("sky.weak");
    let atk = floor_atk * low * (1.0 + effects.fraction("enemy.atk"))
        * if sky_weak { local("rogue_5.skyAtk") } else { 1.0 };
    let hp = floor_hp * low * (1.0 + effects.fraction("enemy.hp"))
        * if sky_weak { local("rogue_5.skyHp") } else { 1.0 };
    let mut runes = Runes::new(THEME);
    for tier in ["NORMAL", "ELITE", "BOSS"] {
        let selector = [
            ("selector.enemy_level_type", tier),
            (
                "selector.enemy_exclude",
                if effects.enabled("talisman.hp") {
                    "enemy_10062_cjblon|enemy_2101_dyspll|enemy_2121_dyspl2"
                } else {
                    "enemy_10062_cjblon"
                },
            ),
        ];
        let elite = matches!(tier, "ELITE" | "BOSS") && effects.enabled("elite.defHp");
        let strength = if tier == "BOSS" {1.0 + effects.fraction("boss.atk")} else {1.0};
        if atk * strength != 1.0 {
            runes.targeted("enemy_atk_down", &[("atk", atk * strength)], &selector);
        }
        let life = if elite { hp * (1.0 + effects.fraction("elite.defHp")) } else { hp };
        if life != 1.0 {
            runes.targeted("enemy_max_hp_down", &[("max_hp", life)], &selector);
        }
        if elite {
            runes.targeted("enemy_def_down", &[("def", 1.0 + effects.fraction("elite.defHp"))], &selector);
        }
        if effects.enabled("enemy.asp") {
            runes.targeted("enemy_attack_speed_down", &[("attack_speed", effects.count("enemy.asp") as f64)], &selector);
        }
        if effects.enabled("enemy.resist") || tier == "BOSS" && effects.enabled("boss.resist") {
            let key = if tier == "BOSS" && effects.enabled("boss.resist") { "boss.resist" } else { "enemy.resist" };
            let scale = 1.0 - effects.fraction(key);
            for prefab in ["enemy_damage_scale[phy]", "enemy_damage_scale[mag]"] {
                let labels = [
                    ("key", prefab),
                    ("selector.enemy_level_type", tier),
                    ("selector.enemy_exclude", "enemy_10062_cjblon"),
                ];
                runes.emit("global_buff_stack_base_one", &[("damage_scale", scale)], &labels);
            }
        }
    }
    if effects.enabled("talisman.hp") {
        let selector = [("selector.enemy", "enemy_2101_dyspll|enemy_2121_dyspl2")];
        runes.targeted("enemy_max_hp_down", &[("max_hp", floor_hp * low * (1.0 + effects.fraction("talisman.hp")))], &selector);
        runes.targeted("enemy_atk_down", &[("atk", atk)], &selector);
    }
    if effects.enabled("deploy") {
        runes.attr("level_char_limit_add", &[("value", effects.count("deploy") as f64)]);
    }
    if effects.enabled("statue.hp") {
        runes.targeted("enemy_max_hp_down", &[("max_hp", 1.0 + effects.fraction("statue.hp"))],
            &[("selector.enemy", "trap_222_rgdysm|trap_258_rgcssm")]);
    }
    if effects.enabled("chess.atkHp") {
        let n = 1.0 + effects.fraction("chess.atkHp");
        let selector = [("selector.enemy", "trap_226_dychss")];
        runes.targeted("enemy_atk_down", &[("atk",n)], &selector);
        runes.targeted("enemy_max_hp_down", &[("max_hp",n)], &selector);
    }
    if effects.enabled("boss.dodge") {
        runes.emit("enemy_talent_blackboard_assign", &[("value", 1.0)],
            &[("selector.enemy","enemy_2126_dycyue"), ("talent_key","MasterBlcok"), ("key","prob")]);
    }
    difficulty_effects::custom_runes(pkg, THEME, &effects, stage, &mut runes);
    if effects.enabled("hidden.enemies") {
        runes.prefab("level_hidden_group_enable", "extra_enemy", &[]);
    }
    runes.entries.extend(wrath_runes(current));
    runes.entries
}

const OPERATORS: &[(&str, &str)] = &[(
    "selector.profession",
    "warrior|sniper|tank|medic|support|caster|special|pioneer",
)];
const ANIMATED: &[(&str, &str)] = &[("selector.tag", "animated")];
const CANDLE_BUFF: &str = "rogue_5_character_in_candle_holder_common_buff";

fn wrath_runes(current: &Value) -> Vec<Value> {
    let mut runes = Runes::new(THEME);
    for id in current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|id| id.as_str()?.strip_prefix("rogue_5_wrath_"))
    {
        let (group, variant) = some_or!(id.split_once('_'), continue);
        let level = match variant.as_bytes().first() {
            Some(b'a') => 0,
            Some(b'b') => 1,
            Some(b'c') => 2,
            _ => 3,
        };
        match group {
            "1" if level < 3 => {
                let professions = match variant {
                    "a_1" => "special",
                    "a_2" => "sniper",
                    "a_3" => "support",
                    "a_4" => "caster",
                    "a_5" => "warrior",
                    "a_6" => "pioneer",
                    "b_1" => "warrior|support",
                    "b_2" => "special|sniper",
                    "b_3" => "caster|pioneer",
                    "c_1" => "warrior|support|special",
                    "c_2" => "pioneer|sniper|caster",
                    _ => continue,
                };
                runes.targeted(
                    "rogue_5_character_first_deploy_with_enemy",
                    &[("cnt", 1.0)],
                    &[
                        ("selector.profession", professions),
                        ("enemy_key", "enemy_2101_dyspll"),
                    ],
                );
            }
            "1" => runes.targeted("periodic_damage[enemy]", &[("damage", 1.0)], ANIMATED),
            "2" if level < 3 => {
                runes.emit("char_attribute_add", &[("cost", (level + 2) as f64)], OPERATORS);
            }
            "2" => {
                runes.emit("char_attribute_add", &[("cost", -6.0)], OPERATORS);
                runes.targeted("rogue_5_first_character_create_card_buff_to_deck",
                    &[("value", 6.0)], OPERATORS);
            }
            "4" if level == 3 => {
                runes.attr("level_life_point_add", &[("value", 1.0)]);
            }
            "5" if level < 3 => {
                runes.targeted("rogue_5_character_deploy_lose_sp",
                    &[("prob", 1.0), ("sp", [0.1, 0.2, 0.3][level])], OPERATORS);
            }
            "5" => {
                runes.emit("char_skill_cost_mul", &[("scale", 0.95)], OPERATORS);
            }
            "6" if level < 3 => {
                runes.targeted(
                    "rogue_5_character_deploy_attribute_down",
                    &[
                        ("prob", [0.1, 0.1, 0.15][level]),
                        ("max_hp", [-0.2, -0.3, -0.4][level]),
                    ],
                    OPERATORS,
                );
            }
            "6" => runes.global(CANDLE_BUFF, &[("max_hp", 0.1)]),
            "7" if level == 3 => runes.global(CANDLE_BUFF, &[("atk", 0.1)]),
            "7" => runes.global("rogue_5_enemy_speg_weather", &[("damage_scale", [1.1, 1.15, 1.25][level])]),
            "8" => {
                let factor = [1.1, 1.2, 1.3, 0.95][level];
                runes.targeted("enemy_atk_down", &[("atk", factor)], ANIMATED);
                if level < 3 {
                    runes.targeted("enemy_max_hp_down", &[("max_hp", factor)], ANIMATED);
                }
            }
            "9" if level < 3 => {
                runes.global(
                    "rogue_5_character_random_add_stun",
                    &[
                        ("prob", [0.005, 0.01, 0.01][level]),
                        ("duration", [0.5, 0.5, 1.0][level]),
                    ],
                );
            }
            "9" => runes.targeted("rogue_5_first_attack_with_stun", &[("duration", 1.0)], OPERATORS),
            "10" => {
                runes.global(
                    "rogue_5_enemy_take_damage_random_sleep",
                    &[("prob", 0.01), ("duration", 5.0)],
                );
                if level == 3 {
                    for prefab in [
                        "enemy_damage_scale[phy]",
                        "enemy_damage_scale[mag]",
                        "enemy_damage_scale[pure]",
                    ] {
                        runes.prefab("global_buff_stack_base_one", prefab, &[("damage_scale", 1.05)]);
                    }
                }
            }
            "11" if level == 3 => {
                runes.attr("level_init_cost_add", &[("value", 3.0)]);
            }
            "12" => {
                let mut labels = vec![("key", "rogue_5_sp_recovery_with_tag")];
                if level < 3 {
                    labels.push(("selector.tag", "sui"));
                }
                runes.emit("global_buff_normal",
                    &[("interval", [4.0, 3.0, 2.0, 3.0][level]), ("sp_value", 1.0)], &labels);
            }
            _ => {}
        }
    }
    runes.entries
}

const GOURDS: [&str; 3] = ["trap_223_dynbox", "trap_224_dyrbox", "trap_225_dysbox"];
const MOVING_GOURD: &str = "enemy_2106_dyremy";
const SCULPTURE: &str = "trap_222_rgdysm";

pub(in crate::rlv2) fn record_battle_loot(
    facts: &mut super::super::rogue_5_mechanics::Rogue5BattleFacts,
    actor: &str,
    event: &str,
    count: i64,
) -> bool {
    if let Some(index) = GOURDS.iter().position(|id| *id == actor && *id == event) {
        facts.gourd_kills[index] = count;
        return true;
    }
    let target = match (actor, event) {
        (MOVING_GOURD, "trap_225_dysbox") => &mut facts.moving_gourd_kills,
        (MOVING_GOURD, "rogue_thief_reach_exit") => &mut facts.gourd_escapes,
        (SCULPTURE, "rgdysm_get_coin") => &mut facts.sculpture_loot,
        (SCULPTURE, "rgdysm_still_alive") => &mut facts.sculptures_alive,
        _ => return false,
    };
    *target = count;
    true
}

pub(in crate::rlv2) fn settle_battle_loot(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outcome: &BattleOutcome,
    player: &mut Value,
    earn: &mut Value,
) -> ((i64, i64), bool) {
    let relics = held_buffs(pkg, current);
    let active = super::super::rogue_5_copper::active_buffs(pkg, current);
    let Some(facts) = outcome.rogue_5() else { return ((0,0), false); };
    let mut gourd_counts = facts.gourd_kills;
    gourd_counts[2] = gourd_counts[2].max(facts.moving_gourd_kills).max(
        outcome
            .enemy_kills
            .get(MOVING_GOURD)
            .copied()
            .unwrap_or(0)
            .clamp(0, 1_000),
    );
    let mut gold = gourd_counts
        .iter()
        .zip([2, 5, 10])
        .map(|(count, gold)| count * gold)
        .sum::<i64>();
    for buff in relics
        .iter()
        .chain(&active)
        .filter(|buff| buff.key == "extra_gold_from_chest")
    {
        if let Some(index) = buff
            .text("id")
            .and_then(|id| GOURDS.iter().position(|trap| *trap == id))
        {
            gold += gourd_counts[index] * buff.num("count").unwrap_or(0.0) as i64;
        }
    }
    gold -= facts.gourd_escapes * 10;
    if gold < 0 {
        let loss = player["property"]["gold"].i64_or_zero()
            .max(0)
            .min(-gold);
        add_property_i64(player, "gold", -loss);
        run_counter_add(state, &["goldSpent"], loss);
    }
    let cost = relics
        .iter()
        .filter(|buff| {
            buff.key == "battle_event_cost"
                && buff.text("id").as_deref() == Some("rogue_5_hp")
                && buff.text("event_key").as_deref() == Some("SIMPLE")
                && buff.text("event_args").as_deref() == Some("trap_222_rgdysm,rgdysm_still_alive")
        })
        .map(|buff| buff.num("count").unwrap_or(0.0) as i64)
        .sum::<i64>();
    let hp = player["property"]["hp"]["current"].i64_or_zero();
    let loss = hp.saturating_sub(1).max(0)
        .min(facts.sculptures_alive.saturating_mul(cost).max(0));
    if loss > 0 {
        add_hp(player, "current", -loss);
        earn["hp"] = json!(earn["hp"].i64_or_zero().saturating_sub(loss));
        earn["damage"] = json!(earn["damage"].i64_or_zero().saturating_add(loss));
    }
    ((gold.max(0), facts.sculpture_loot * 4), loss > 0)
}

pub(in crate::rlv2) fn tag_rewards(
    rewards: &mut Vec<Value>,
    (gourd_gold, sculpture_gold): (i64, i64),
    copper_gift: Option<usize>,
) {
    let mut open = (0..).filter(|index| !matches!(index, 1 | 4 | 5));
    for (position, group) in rewards.iter_mut().enumerate() {
        group["index"] = if copper_gift == Some(position) {
            json!(4)
        } else {
            json!(open.next().unwrap_or_default())
        };
    }
    for (index, count) in [(1, gourd_gold), (5, sculpture_gold)] {
        if count > 0 {
            rewards.push(json!({"index": index, "done": 0, "items": [{"id": GOLD, "count": count, "sub": 0}]}));
        }
    }
    rewards.sort_by_key(|reward| reward["index"].as_i64());
}

pub(in crate::rlv2) fn duel_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    snapshot: &Value,
    group: i64,
    won: bool,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let current = some_or!(state.get(&["rlv2", "current"]), return Ok(Vec::new()));
    let stage = snapshot["stage"].str_or_empty();
    let battle_id = snapshot["battleId"].str_or_empty();
    let doubles = matches!(stage, "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c" | "ro5_duel_4");
    let key = format!("duel|{battle_id}");
    let roll = seed(now, THEME, &key);
    let tickets = recruit::profession_tickets(detail, THEME);
    let mut rewards = Vec::new();
    let mut reward = |items: Vec<Value>| {
        if !items.is_empty() {
            rewards.push(json!({"index": rewards.len(), "done": 0, "items": items}));
        }
    };
    let (coins, extra_tickets) = match (won, group, doubles) {
        (true, 1, _) => (2, 0),
        (true, 2, _) => (1, 0),
        (true, 3, _) => (0, 1 + rng_below(&mut SeededRng::new(roll), 2)),
        (false, 1, _) => (1, 0),
        (false, 2, _) | (false, 3, false) => (2, 0),
        (false, 3, true) => (1, 1),
        _ => (0, 0),
    };
    let unlocked = crate::rlv2::development::run_nodes(state, THEME);
    let coin_choices = 1 + native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::CoinOptions, None) as usize;
    for slot in 0..coins {
        reward(
            super::super::rogue_5_copper::stock_coin_options(
                detail, now, &format!("{key}|coin|{slot}"), false, coin_choices,
            )
            .into_iter()
            .enumerate()
            .map(|(sub, (id, _))| json!({"id": id, "count": 1, "sub": sub}))
            .collect(),
        );
    }
    for id in pick_n(roll ^ 1, &tickets, extra_tickets) {
        let id = super::super::battle_reward::recruit_ticket_variant(pkg, &current, THEME, &id, "battle");
        reward(vec![json!({"id": id, "count": 1, "sub": 0})]);
    }
    if won && matches!(group, 2 | 3) {
        if let Some(id) = rogue_5_mechanics::pick_relics(state, detail, &current, false, roll ^ 2, 1)?.first() {
            reward(vec![json!({"id": id, "count": 1, "sub": 0})]);
        }
    }
    let choices: Vec<_> = pick_n(roll ^ 3, &tickets, 2)
        .into_iter()
        .enumerate()
        .map(|(sub, id)| json!({"id": id, "count": 1, "sub": sub}))
        .collect();
    if !choices.is_empty() {
        let mut choice_group = vec![json!({"index": 0, "done": 0, "items": choices})];
        super::super::battle_reward::append_recruit_ticket_rewards(
            state, pkg, detail, THEME, now, battle_id, &mut choice_group,
        )?;
        rewards.extend(choice_group);
    }
    Ok(rewards)
}
