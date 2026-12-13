use std::collections::BTreeSet;

use super::super::*;

const THEME: &str = "rogue_5";
const GOLD: &str = "rogue_5_gold";
const EXP: &str = "rogue_5_exp";

fn held_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|item| item["used"].as_bool() != Some(true))
        .filter_map(|item| item["id"].as_str())
        .filter_map(|id| relic_buffs(pkg, THEME, id))
        .flatten()
        .collect()
}

pub(in crate::rlv2) fn level_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    previous_level: i64,
    now: i64,
) -> Result<(), RuleError> {
    let level = player["property"]["level"].as_i64().unwrap_or(previous_level);
    if level <= previous_level {
        return Ok(());
    }
    for buff in held_buffs(pkg, current).into_iter().filter(|buff| buff.key == "player_level_rewards") {
        let threshold = buff.num("level").unwrap_or(0.) as i64;
        if previous_level < threshold && threshold <= level {
            let Some(id) = buff.text("id") else { continue };
            let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("界园主题缺失"))?;
            let count = buff.num("count").unwrap_or(1.) as i64;
            grant_reward_item(state, pkg, THEME, &detail, player, current, &json!({"id": id, "count": count}), now)?;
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
        super::super::jiyuan_mechanics::RECALL_STAGE => return Some((70, 8)),
        "ro5_b_1" | "ro5_b_2" | "ro5_b_3" => return Some((32, 5)),
        "ro5_b_1_b" | "ro5_b_2_b" | "ro5_b_3_b" => return Some((36, 5)),
        _ => {}
    }
    if super::super::jiyuan_mechanics::trial(stage) {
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
    let active = super::super::jiyuan_copper::active_buffs(pkg, current);
    if active.iter().any(|buff| {
        buff.key == "unlock_system" && buff.text("type").as_deref() == Some("BATTLE_NO_EXP")
    }) {
        return vec![-100];
    }
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let mut bonus =
        super::super::development::theme_display_values(pkg, THEME, unlocked.as_ref(), "display_exp")
            .collect::<Vec<_>>();
    let relics = held_buffs(pkg, current);
    bonus.extend(battle_bonus(&relics, EXP));
    let drawn = super::super::jiyuan_copper::lucky_counts(pkg, current, None, true);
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
    let coins = super::super::jiyuan_copper::active_buffs(pkg, current);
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
    let old_hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
    let max_hp = player["property"]["hp"]["max"].as_i64().unwrap_or(old_hp);
    let hp = (old_hp + hp).clamp(i64::from(old_hp > 0), max_hp.max(old_hp)) - old_hp;
    add_hp(player, "current", hp);
    let shield = super::super::jiyuan_copper::gain_count(pkg, current, "rogue_5_shield", shield);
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
    let Some(items) = current["inventory"]["relic"].as_object_mut() else {
        return false;
    };
    let mut changed = false;
    for item in items.values_mut() {
        let Some(buffs) = item["id"]
            .as_str()
            .and_then(|id| relic_buffs(pkg, THEME, id))
        else {
            continue;
        };
        let Some(buff) = buffs.iter().find(|buff| buff.key == effect) else {
            continue;
        };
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
    let owned = super::super::jiyuan_copper::lucky_counts(pkg, current, None, false);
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
) -> Result<(), RuleError> {
    if !sky_victory && gained_candles <= 0 {
        return Ok(());
    }
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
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
    pkg: &Package,
    current: &mut Value,
    draw: &Value,
    now: i64,
) -> Result<(), RuleError> {
    let Some(slots) = draw["copper"].as_array() else {
        return Ok(());
    };
    let lucky = super::super::jiyuan_copper::lucky_counts(pkg, current, Some(slots), false);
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
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Err(RuleError::internal("界园主题缺失"));
    };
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
            grant_reward_item(
                state,
                pkg,
                THEME,
                &detail,
                &mut player,
                current,
                &json!({"id": id, "count": count}),
                now,
            )?;
        }
    }
    let coins = super::super::jiyuan_copper::newly_drawn_buffs(pkg, current, draw);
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
        let count = cost - player["property"]["exp"].as_i64().unwrap_or(0);
        if count > 0 {
            grant_reward_item(
                state,
                pkg,
                THEME,
                &detail,
                &mut player,
                current,
                &json!({"id": EXP, "count": count}),
                now,
            )?;
        }
    }
    current["player"] = player;
    Ok(())
}

fn rune(key: &str, amounts: &[(&str, f64)], labels: &[(&str, &str)]) -> Value {
    let blackboard = amounts
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value, "valueStr": null}))
        .chain(
            labels
                .iter()
                .map(|(key, text)| json!({"key": key, "value": 0, "valueStr": text})),
        )
        .collect::<Vec<_>>();
    json!({"key": key, "blackboard": blackboard})
}

fn global(prefab: &str, amounts: &[(&str, f64)], selectors: &[(&str, &str)]) -> Value {
    let mut labels = vec![("key", prefab)];
    labels.extend_from_slice(selectors);
    rune("global_buff_normal", amounts, &labels)
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, stage: &str, zone: i64) -> Vec<Value> {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Vec::new();
    };
    let grade = current["game"]["equivalentGrade"]
        .as_i64()
        .or_else(|| current["game"]["modeGrade"].as_i64())
        .unwrap_or(0);
    let boss_value = detail.records("Difficulties")
        .find(|row| {
            row.i64("ModeDifficulty") == Some(mode_id("NORMAL")) && row.i64("Grade") == Some(grade)
        })
        .and_then(|row| row.i64("BossValue"))
        .unwrap_or(0);
    let sky = stage.starts_with("ro5_sv_");
    let main_zone = if sky {
        current["player"]["trace"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|node| node["zone"].as_i64())
            .filter(|zone| (1..=8).contains(zone))
            .max()
            .unwrap_or(0)
    } else {
        zone.clamp(0, 8)
    };
    let mut factor = (1.0 + boss_value as f64 / 100.0).powi(main_zone as i32);
    factor *= match grade {
        0 => 0.8,
        1 => 0.9,
        _ => 1.0,
    };
    let (mut atk, mut hp) = (factor, factor);
    if sky && grade == 0 {
        atk *= 0.75;
        hp *= 0.5;
    }
    if grade >= 4 {
        hp *= 1.4;
    }
    if grade >= 11 {
        atk *= 1.2;
    }
    let mut runes = Vec::new();
    for tier in ["NORMAL", "ELITE", "BOSS"] {
        let selector = [
            ("selector.enemy_level_type", tier),
            (
                "selector.enemy_exclude",
                if grade >= 4 {
                    "enemy_10062_cjblon|enemy_2101_dyspll|enemy_2121_dyspl2"
                } else {
                    "enemy_10062_cjblon"
                },
            ),
        ];
        let elite = matches!(tier, "ELITE" | "BOSS") && grade >= 8;
        let strength = if tier == "BOSS" && grade >= 17 {
            1.2
        } else {
            1.0
        };
        if atk * strength != 1.0 {
            runes.push(global(
                "enemy_atk_down",
                &[("atk", atk * strength)],
                &selector,
            ));
        }
        let life = if elite { hp * 1.2 } else { hp };
        if life != 1.0 {
            runes.push(global("enemy_max_hp_down", &[("max_hp", life)], &selector));
        }
        if elite {
            runes.push(global("enemy_def_down", &[("def", 1.2)], &selector));
        }
        if grade >= 16 {
            runes.push(global(
                "enemy_attack_speed_down",
                &[("attack_speed", 20.0)],
                &selector,
            ));
        }
        if grade >= 5 {
            let scale = if tier == "BOSS" && grade >= 14 {
                0.8
            } else {
                0.9
            };
            for prefab in ["enemy_damage_scale[phy]", "enemy_damage_scale[mag]"] {
                let labels = [
                    ("key", prefab),
                    ("selector.enemy_level_type", tier),
                    ("selector.enemy_exclude", "enemy_10062_cjblon"),
                ];
                runes.push(rune(
                    "global_buff_stack_base_one",
                    &[("damage_scale", scale)],
                    &labels,
                ));
            }
        }
    }
    if grade >= 4 {
        let selector = [("selector.enemy", "enemy_2101_dyspll|enemy_2121_dyspl2")];
        runes.push(global(
            "enemy_max_hp_down",
            &[("max_hp", factor * 1.5)],
            &selector,
        ));
        runes.push(global("enemy_atk_down", &[("atk", atk)], &selector));
    }
    if grade >= 9 {
        runes.push(rune("level_char_limit_add", &[("value", -1.0)], &[]));
    }
    if grade >= 13 {
        runes.push(global(
            "enemy_max_hp_down",
            &[("max_hp", 1.5)],
            &[("selector.enemy", "trap_222_rgdysm|trap_258_rgcssm")],
        ));
    }
    for (threshold, enemy, attribute, prefab, factor) in [
        (
            14,
            "enemy_2119_dyshhj|enemy_2119_dyshhj_2",
            "atk",
            "enemy_atk_down",
            1.5,
        ),
        (15, "trap_226_dychss", "atk", "enemy_atk_down", 1.5),
        (15, "trap_226_dychss", "max_hp", "enemy_max_hp_down", 1.5),
        (16, "enemy_2123_dyjsww", "max_hp", "enemy_max_hp_down", 2.0),
        (16, "enemy_2124_dyjsfg", "atk", "enemy_atk_down", 2.0),
        (
            17,
            "enemy_2130_dyswrd|enemy_2131_dyfire",
            "atk",
            "enemy_atk_down",
            2.0,
        ),
    ] {
        if grade >= threshold {
            runes.push(global(
                prefab,
                &[(attribute, factor)],
                &[("selector.enemy", enemy)],
            ));
        }
    }
    boss_skill_runes(grade, stage, &mut runes);
    if grade >= 18 {
        runes.push(rune(
            "level_hidden_group_enable",
            &[],
            &[("key", "extra_enemy")],
        ));
    }
    runes.extend(wrath_runes(current));
    runes
}

fn boss_skill_runes(grade: i64, stage: &str, runes: &mut Vec<Value>) {
    if grade >= 16 && stage == "ro5_b_7" {
        // 高难召唤分支定义在客户端读取的拓展Ⅱ关卡中。
        runes.push(rune(
            "enemy_skill_blackboard_assign",
            &[],
            &[
                ("selector.enemy", "enemy_2123_dyjsww"),
                ("skill_name", "SummonBranchEnemy"),
                ("key", "branch_id"),
                ("value_str", "dyjsww_summon_hard"),
            ],
        ));
    }

    for (threshold, enemy, skill, key, value) in [
        (13, "enemy_2118_dylbhm", "ChangeYinYang", "hp_ratio", 1.5),
        (
            14,
            "enemy_2119_dyshhj|enemy_2119_dyshhj_2",
            "Bombard",
            "respawn_time",
            90.0,
        ),
        (17, "enemy_2126_dycyue", "SendPunchCard", "cnt", 2.0),
        (17, "enemy_2127_dysuih", "SendFireCard", "cnt", 2.0),
    ] {
        if grade >= threshold {
            runes.push(rune(
                "enemy_skill_blackboard_assign",
                &[("value", value)],
                &[("selector.enemy", enemy), ("skill_name", skill), ("key", key)],
            ));
        }
    }

    for (threshold, enemy, talent, key, value) in [
        (10, "enemy_2121_dyspl2", "Possess", "atk", 0.5),
        (15, "enemy_2121_dyspl2", "Possess", "range_radius", 0.8),
        (15, "enemy_2121_dyspl2", "Possess", "is_hard_level", 1.0),
        (15, "enemy_2121_dyspl2", "Possess", "ep_damage_ratio", 0.2),
        (18, "enemy_2126_dycyue", "MasterBlcok", "prob", 1.0),
    ] {
        if grade >= threshold {
            runes.push(rune(
                "enemy_talent_blackboard_assign",
                &[("value", value)],
                &[("selector.enemy", enemy), ("talent_key", talent), ("key", key)],
            ));
        }
    }
}

const OPERATORS: &[(&str, &str)] = &[(
    "selector.profession",
    "warrior|sniper|tank|medic|support|caster|special|pioneer",
)];
const ANIMATED: &[(&str, &str)] = &[("selector.tag", "animated")];
const CANDLE_BUFF: &str = "rogue_5_character_in_candle_holder_common_buff";

fn wrath_runes(current: &Value) -> Vec<Value> {
    let mut runes = Vec::new();
    for id in current["module"]["wrath"]["wraths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str()?.strip_prefix("rogue_5_wrath_"))
    {
        let Some((group, variant)) = id.split_once('_') else {
            continue;
        };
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
                runes.push(global(
                    "rogue_5_character_first_deploy_with_enemy",
                    &[("cnt", 1.0)],
                    &[
                        ("selector.profession", professions),
                        ("enemy_key", "enemy_2101_dyspll"),
                    ],
                ));
            }
            "1" => runes.push(global(
                "periodic_damage[enemy]",
                &[("damage", 1.0)],
                ANIMATED,
            )),
            "2" if level < 3 => {
                runes.push(rune(
                    "char_attribute_add",
                    &[("cost", (level + 2) as f64)],
                    OPERATORS,
                ));
            }
            "2" => {
                runes.push(rune("char_attribute_add", &[("cost", -6.0)], OPERATORS));
                runes.push(global(
                    "rogue_5_first_character_create_card_buff_to_deck",
                    &[("value", 6.0)],
                    OPERATORS,
                ));
            }
            "4" if level == 3 => {
                runes.push(rune("level_life_point_add", &[("value", 1.0)], &[]));
            }
            "5" if level < 3 => {
                runes.push(global(
                    "rogue_5_character_deploy_lose_sp",
                    &[("prob", 1.0), ("sp", [0.1, 0.2, 0.3][level])],
                    OPERATORS,
                ));
            }
            "5" => {
                runes.push(rune("char_skill_cost_mul", &[("scale", 0.95)], OPERATORS));
            }
            "6" if level < 3 => {
                runes.push(global(
                    "rogue_5_character_deploy_attribute_down",
                    &[
                        ("prob", [0.1, 0.1, 0.15][level]),
                        ("max_hp", [-0.2, -0.3, -0.4][level]),
                    ],
                    OPERATORS,
                ));
            }
            "6" => runes.push(global(CANDLE_BUFF, &[("max_hp", 0.1)], &[])),
            "7" if level == 3 => runes.push(global(CANDLE_BUFF, &[("atk", 0.1)], &[])),
            "7" => runes.push(global(
                "rogue_5_enemy_speg_weather",
                &[("damage_scale", [1.1, 1.15, 1.25][level])],
                &[],
            )),
            "8" => {
                let factor = [1.1, 1.2, 1.3, 0.95][level];
                runes.push(global("enemy_atk_down", &[("atk", factor)], ANIMATED));
                if level < 3 {
                    runes.push(global("enemy_max_hp_down", &[("max_hp", factor)], ANIMATED));
                }
            }
            "9" if level < 3 => {
                runes.push(global(
                    "rogue_5_character_random_add_stun",
                    &[
                        ("prob", [0.005, 0.01, 0.01][level]),
                        ("duration", [0.5, 0.5, 1.0][level]),
                    ],
                    &[],
                ));
            }
            "9" => runes.push(global(
                "rogue_5_first_attack_with_stun",
                &[("duration", 1.0)],
                OPERATORS,
            )),
            "10" => {
                runes.push(global(
                    "rogue_5_enemy_take_damage_random_sleep",
                    &[("prob", 0.01), ("duration", 5.0)],
                    &[],
                ));
                if level == 3 {
                    for prefab in [
                        "enemy_damage_scale[phy]",
                        "enemy_damage_scale[mag]",
                        "enemy_damage_scale[pure]",
                    ] {
                        runes.push(rune(
                            "global_buff_stack_base_one",
                            &[("damage_scale", 1.05)],
                            &[("key", prefab)],
                        ));
                    }
                }
            }
            "11" if level == 3 => {
                runes.push(rune("level_init_cost_add", &[("value", 3.0)], &[]));
            }
            "12" => {
                let mut labels = vec![("key", "rogue_5_sp_recovery_with_tag")];
                if level < 3 {
                    labels.push(("selector.tag", "sui"));
                }
                runes.push(rune(
                    "global_buff_normal",
                    &[("interval", [4.0, 3.0, 2.0, 3.0][level]), ("sp_value", 1.0)],
                    &labels,
                ));
            }
            _ => {}
        }
    }
    runes
}

const GOURDS: [&str; 3] = ["trap_223_dynbox", "trap_224_dyrbox", "trap_225_dysbox"];
const MOVING_GOURD: &str = "enemy_2106_dyremy";
const SCULPTURE: &str = "trap_222_rgdysm";

pub(in crate::rlv2) fn record_battle_loot(
    facts: &mut super::super::jiyuan_mechanics::JiyuanBattleFacts,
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
    let active = super::super::jiyuan_copper::active_buffs(pkg, current);
    let facts = &outcome.jiyuan;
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
        let loss = player["property"]["gold"]
            .as_i64()
            .unwrap_or(0)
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
    let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
    let loss = hp.saturating_sub(1).max(0)
        .min(facts.sculptures_alive.saturating_mul(cost).max(0));
    if loss > 0 {
        add_hp(player, "current", -loss);
        earn["hp"] = json!(earn["hp"].as_i64().unwrap_or(0).saturating_sub(loss));
        earn["damage"] = json!(earn["damage"].as_i64().unwrap_or(0).saturating_add(loss));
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
) -> Result<Vec<Value>, RuleError> {
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Ok(Vec::new());
    };
    let stage = snapshot["stage"].as_str().unwrap_or_default();
    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
    let doubles = matches!(stage, "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c" | "ro5_duel_4");
    let key = format!("duel|{battle_id}");
    let roll = seed(now, THEME, &key);
    let tickets = super::super::jiyuan_mechanics::profession_tickets(detail);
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
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let coin_choices = 1 + usize::from(buff_unlocked(unlocked.as_ref(), "rogue_5_outbuff_27"));
    for slot in 0..coins {
        reward(
            super::super::jiyuan_copper::stock_coin_options(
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
        let held: BTreeSet<_> = current["inventory"]["relic"]
            .as_object()
            .into_iter()
            .flat_map(|items| items.values())
            .filter_map(|item| item["id"].as_str())
            .collect();
        let pool: Vec<_> = item_pool(detail, THEME, "relic")
            .into_iter()
            .filter(|id| !held.contains(id.as_str()))
            .collect();
        if let Some(id) = pick_n(roll ^ 2, &pool, 1).first() {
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
