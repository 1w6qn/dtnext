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

/// Called only after the validated transition into an actual sky visit.
pub(in crate::rlv2) fn on_enter_sky(pkg: &Package, current: &mut Value) {
    crate::rlv2::battle::layers::advance(pkg, current, THEME, "layer_teleport_in", |_, _| Some(1));
}

/// The caller has accepted this choice from its actual pending scene. Only
/// the held slot named by the package's upgrade list changes; nothing is reissued.
pub(in crate::rlv2) fn record_choice_layers(
    pkg: &Package, current: &mut Value, scene_id: &str, choice_id: &str,
) -> bool {
    if current["game"]["theme"].as_str() != Some(THEME) { return false; }
    let Some(detail) = pkg.rogue_detail(THEME) else { return false; };
    if detail.dict_record("ChoiceScenes", scene_id).is_none()
        || detail.dict_record("Choices", choice_id).is_none()
    {
        return false;
    }
    crate::rlv2::battle::layers::advance(pkg, current, THEME, "layer_select_choice", |_, buff| {
        buff.label_value("choices")?.split(',').any(|id| id.trim() == choice_id).then_some(1)
    })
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
            RunRewards::new(pkg, THEME, &detail, now)
                .from_level_up()
                .give(state, player, current, &id, count)?;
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

/// A committed payment is one trigger regardless of the number of hit points.
pub(in crate::rlv2) fn record_hp_cost(pkg: &Package, current: &mut Value, paid: i64) -> bool {
    paid > 0 && super::super::battle::layers::advance(pkg, current, THEME, "layer_item_cost", |_, buff| {
        (buff.label_value("id") == Some("rogue_5_hp")).then_some(1)
    })
}

pub(in crate::rlv2) fn advance_winning_layers(
    pkg: &Package, current: &mut Value, battle_seed: u64,
) -> bool {
    super::super::battle::layers::advance(pkg, current, THEME, "layer_after_battle_data", |slot, buff| {
        if buff.num("is_success") != Some(1.0) || buff.label_value("suffix").is_some() {
            return None;
        }
        let probability = buff.num("prob").unwrap_or(1.0);
        let mut rng = SeededRng::new(seed(battle_seed as i64, THEME, slot));
        ((0.0..=1.0).contains(&probability) && rng_chance(&mut rng, probability))
            .then(|| buff.num("scale").unwrap_or(1.0) as i64)
    })
}

pub(in crate::rlv2) fn finish_band_node(pkg: &Package, current: &mut Value, player: &mut Value, battle: bool) {
    use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
    let zone = player["cursor"]["zone"].i64_or_zero();
    let location = if super::super::portal::is_sky_zone(current, zone) { "node_sky" } else { "node" };
    let node = if battle { "BAT" } else { "NOBAT" };
    let effects = View::for_run(pkg, current).bands(Phase::Map, false);
    let cost = effects.amount(EffectQuery::new("node_finish_cost", "count", Stack::Sum)
        .with_label("id", "rogue_5_hp").with_label(location, node))
        .filter(|n| n.is_finite() && *n > 0.0 && n.fract() == 0.0).unwrap_or_default() as i64;
    let before = player["property"]["hp"]["current"].i64_or_zero();
    let paid = cost.min(before.saturating_sub(1).max(0));
    if paid > 0 {
        add_hp(player, "current", -paid);
        record_hp_cost(pkg, current, paid);
    }
}

pub(in crate::rlv2) fn failure_protection(
    pkg: &Package, current: &Value, stage: &str, kind: i64, zone_end: bool,
) -> Option<(String, i64)> {
    let stage = pkg.rogue_detail(THEME)?.dict_record("Stages", stage)?;
    if zone_end || kind & 4 != 0 || stage.i64("IsBoss")? != 0 { return None; }
    content::active_relic_buffs(pkg, current, THEME).find_map(|(slot, buffs)| {
        let hp = buffs.iter().find(|buff| buff.key == "battle_fail_protect")?.num("hp")?;
        (hp.is_finite() && hp >= 1.0 && hp.fract() == 0.0)
            .then(|| (slot.as_str().to_owned(), hp as i64))
    })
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
        let cost = super::super::battle::player_level_table(&detail)?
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

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, stage: &str, zone: i64) -> RuleResult<Vec<Value>> {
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
        if effects.enabled("enemy.resist") {
            let scale = 1.0 - effects.fraction("enemy.resist");
            for prefab in ["enemy_damage_scale[phy]", "enemy_damage_scale[mag]"] {
                let labels = [
                    ("key", prefab),
                    ("selector.enemy_level_type", tier),
                    ("selector.enemy_exclude", "enemy_10062_cjblon"),
                ];
                runes.emit("global_buff_stack_base_one", &[("damage_scale", scale)], &labels);
            }
        }
        if tier == "BOSS" && effects.enabled("boss.resist") {
            // Separate native incoming-physical/magical resistance; it must
            // not replace the earlier all-enemy source or guess a joint rate.
            runes.targeted("enemy_damage_resistance[inf]",
                &[("damage_resistance", effects.fraction("boss.resist"))],
                &[("selector.enemy_level_type", tier), ("selector.enemy_exclude", "enemy_10062_cjblon")]);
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
        runes.emit("char_attribute_mul", &[("max_hp", effects.fraction("statue.hp"))],
            &[("selector.char", SCULPTURE), ("selector.profession", "trap")]);
    }
    if effects.enabled("chess.atkHp") {
        let n = effects.fraction("chess.atkHp");
        runes.emit("char_attribute_mul", &[("atk", n), ("max_hp", n)],
            &[("selector.char", CHESS_PIECE), ("selector.profession", "trap")]);
    }
    if effects.enabled("boss.dodge") {
        runes.emit("enemy_talent_blackboard_assign", &[("value", 1.0)],
            &[("selector.enemy","enemy_2126_dycyue"), ("talent_key","MasterBlcok"), ("key","prob")]);
    }
    difficulty_effects::conditional_runes(pkg, THEME, &effects, stage, &mut runes)?;
    if effects.enabled("hidden.enemies") {
        runes.prefab("level_hidden_group_enable", "extra_enemy", &[]);
    }
    runes.entries.extend(wrath_runes(pkg, current));
    Ok(runes.entries)
}

const OPERATORS: &[(&str, &str)] = &[(
    "selector.profession",
    "warrior|sniper|tank|medic|support|caster|special|pioneer",
)];
const ANIMATED: &[(&str, &str)] = &[("selector.tag", "animated")];
const CANDLE_BUFF: &str = "rogue_5_character_in_candle_holder_common_buff";

fn active_wrath<'a>(pkg: &'a Package, current: &Value) -> Vec<(&'a str, bool, &'a str)> {
    let mut seen = std::collections::BTreeSet::new();
    current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|id| {
            let row = difficulty_effects::module_row(pkg, THEME, "Wrath", "WrathData", id.as_str()?)?;
            let group = row.nonempty_str("Group")?.strip_prefix("rogue_5_wrath_")?;
            let text = row.nonempty_str("FunctionDesc")?;
            seen.insert(group).then_some((group, row.bool("IsPacified") == Some(true), text))
        }).collect()
}

fn wrath_professions(text: &str) -> Option<String> {
    let names = text.strip_suffix("干员首次部署后立即受到便符附着")?;
    let professions = names.split('、').map(|name| Some(match name {
        "近卫" => "warrior",
        "狙击" => "sniper",
        "重装" => "tank",
        "医疗" => "medic",
        "辅助" => "support",
        "术师" => "caster",
        "特种" => "special",
        "先锋" => "pioneer",
        _ => return None,
    })).collect::<Option<Vec<_>>>()?;
    Some(professions.join("|"))
}

fn wrath_runes(pkg: &Package, current: &Value) -> Vec<Value> {
    use difficulty_effects::decimal_after;
    let mut runes = Runes::new(THEME);
    for (group, pacified, desc) in active_wrath(pkg, current) {
        let desc = desc.replace('％', "%");
        let num = |before, unit| decimal_after(&desc, before, unit);
        let pct = |before| num(before, "%").map(|value| value / 100.0);
        match (group, pacified) {
            ("1", false) => {
                if let Some(professions) = wrath_professions(&desc) {
                    runes.targeted("rogue_5_character_first_deploy_with_enemy", &[("cnt", 1.0)],
                        &[("selector.profession", &professions), ("enemy_key", "enemy_2101_dyspll")]);
                }
            }
            ("1", true) => {
                if let Some(damage) = num("所有【化物】敌人每秒受到", "点伤害") {
                    runes.targeted("periodic_damage[enemy]", &[("damage", damage)], ANIMATED);
                }
            }
            ("2", first_only) => {
                let marker = if first_only { "首位干员部署费用" } else { "干员部署费用" };
                if let Some(cost) = num(marker, "") {
                    runes.emit("char_attribute_add", &[("cost", cost)], OPERATORS);
                    if first_only {
                        runes.targeted("rogue_5_first_character_create_card_buff_to_deck",
                            &[("value", -cost)], OPERATORS);
                    }
                }
            }
            ("4", true) => {
                if let Some(hp) = num("每场战斗获得", "点临时目标生命值") {
                    runes.attr("level_life_point_add", &[("value", hp)]);
                }
            }
            ("5", false) => {
                if let Some(sp) = num("所有我方干员部署时，流失", "%最大技力值") {
                    runes.targeted("rogue_5_character_deploy_lose_sp",
                        &[("prob", 1.0), ("sp", sp / 100.0)], OPERATORS);
                }
            }
            ("5", true) => {
                if let Some(sp) = pct("所有我方干员技力消耗") {
                    runes.emit("char_skill_cost_mul", &[("scale", 1.0 + sp)], OPERATORS);
                }
            }
            ("6", false) => {
                if let (Some(prob), Some(hp)) = (num("所有我方干员部署时，有", "%概率"), pct("最大生命值")) {
                    runes.targeted("rogue_5_character_deploy_attribute_down",
                        &[("prob", prob / 100.0), ("max_hp", hp)], OPERATORS);
                }
            }
            ("6", true) => {
                if let Some(hp) = pct("【伺烛客】生命值") {
                    runes.global(CANDLE_BUFF, &[("max_hp", hp)]);
                }
            }
            ("7", false) => {
                if let Some(damage) = num("所有敌人对非秉烛状态干员造成", "%额外伤害") {
                    runes.global("rogue_5_enemy_speg_weather", &[("damage_scale", 1.0 + damage / 100.0)]);
                }
            }
            ("7", true) => {
                if let Some(atk) = pct("【伺烛客】攻击力") {
                    runes.global(CANDLE_BUFF, &[("atk", atk)]);
                }
            }
            ("8", _) => {
                let marker = if pacified { "【化物】敌人攻击力" } else { "【化物】敌人生命值、攻击力" };
                if let Some(delta) = pct(marker) {
                    let factor = 1.0 + delta;
                    runes.targeted("enemy_atk_down", &[("atk", factor)], ANIMATED);
                    if !pacified {
                        runes.targeted("enemy_max_hp_down", &[("max_hp", factor)], ANIMATED);
                    }
                }
            }
            ("9", false) => {
                if let (Some(prob), Some(duration)) = (num("所有我方单位造成伤害后有", "%概率晕眩"), num("%概率晕眩", "秒")) {
                    runes.global("rogue_5_character_random_add_stun", &[("prob", prob / 100.0), ("duration", duration)]);
                }
            }
            ("9", true) => {
                if let Some(duration) = num("首次伤害时还会使敌方晕眩", "秒") {
                    runes.targeted("rogue_5_first_attack_with_stun", &[("duration", duration)], OPERATORS);
                }
            }
            ("10", _) => {
                if let (Some(prob), Some(duration)) = (num("所有敌方受到伤害后有", "%概率【沉睡】"), num("【沉睡】", "秒")) {
                    runes.global("rogue_5_enemy_take_damage_random_sleep", &[("prob", prob / 100.0), ("duration", duration)]);
                }
                if let Some(delta) = pct("所有敌方受到伤害+") {
                    for prefab in ["enemy_damage_scale[phy]", "enemy_damage_scale[mag]", "enemy_damage_scale[pure]"] {
                        runes.prefab("global_buff_stack_base_one", prefab, &[("damage_scale", 1.0 + delta)]);
                    }
                }
            }
            ("11", _) => {
                if desc.starts_with("所有干员形象不可见") {
                    // Same native appearance-only ability as Sami, Sarkaz
                    // and Blackstream. Unlike the combat invisibility flag,
                    // this does not change targeting or attackability.
                    runes.prefab("char_ability_new", "rogue_3_SetSpineColorBalck", &[]);
                }
                if pacified {
                    if let Some(cost) = num("初始部署费用", "") {
                        runes.attr("level_init_cost_add", &[("value", cost)]);
                    }
                }
            }
            ("12", _) => {
                let marker = if pacified { "所有干员每" } else { "所有岁阵营干员每" };
                if let Some(interval) = num(marker, "秒回复一点技力") {
                    let numbers = [("interval", interval), ("sp_value", 1.0)];
                    if pacified {
                        // This native template still counts deployed Sui
                        // operators but does not end on a non-Sui receiver.
                        let mut recipients = vec![("selector.side", "ally")];
                        recipients.extend_from_slice(OPERATORS);
                        runes.targeted("rogue_5_sp_recovery_with_tag[exclude_self]", &numbers, &recipients);
                    } else {
                        runes.targeted("rogue_5_sp_recovery_with_tag", &numbers, &[("selector.tag", "sui")]);
                    }
                }
            }
            _ => {}
        }
    }
    runes.entries
}

/// Fires on accepted scene landings, not on preview, option selection or replay.
pub(in crate::rlv2) fn wrath_on_nonbattle_entry(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, sequence: i64,
) {
    let mut effects = buffs::BuffSet::default();
    let phase = buffs::Phase::Map.name();
    for (group, pacified, desc) in active_wrath(pkg, current) {
        if group != "4" || pacified {
            continue;
        }
        let desc = desc.replace('％', "%");
        let Some(prob) = difficulty_effects::decimal_after(&desc, "每进入一个非战斗节点，有", "%概率")
            .filter(|n| (0.0..=100.0).contains(n)) else { continue; };
        let Some(cost) = difficulty_effects::number_after(&desc, "目标生命值", "")
            .filter(|n| *n < 0) else { continue; };
        let mut buff = RelicBuff::scalar("node_entry_resource_cost", "prob", prob / 100.0);
        buff.entries.push(("hp".into(), Some(cost as f64), None));
        if desc.contains("%概率希望、目标生命值") {
            buff.entries.push(("hope".into(), Some(cost as f64), None));
        }
        effects.emit_once(phase, "rogue_5_wrath_4", 0, buff);
    }
    let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("wrath|scene|{sequence}")));
    for buff in effects.iter(phase, "node_entry_resource_cost") {
        if !buff.num("prob").is_some_and(|prob| rng_chance(&mut rng, prob)) {
            continue;
        }
        let player = &mut current["player"];
        let mut paid_hp = 0;
        if let Some(before) = player.pointer("/property/hp/current").and_then(Value::as_i64).filter(|n| *n > 1) {
            let hp = buff.num("hp").unwrap_or_default() as i64;
            paid_hp = before.saturating_sub(before.saturating_add(hp).max(1));
            add_hp(player, "current", -paid_hp);
        }
        // 失去的是当前希望，不降低希望上限，也不透支之后的招募。
        if let Some(hope) = player.pointer_mut("/property/population").and_then(Value::as_object_mut) {
            let max = hope.field_i64("max").unwrap_or_default();
            let spent = hope.field_i64("cost").unwrap_or_default();
            let loss = (-(buff.num("hope").unwrap_or_default() as i64)).min(max.saturating_sub(spent).max(0));
            if loss > 0 {
                hope.insert("cost".into(), json!(spent.saturating_add(loss)));
            }
        }
        record_hp_cost(pkg, current, paid_hp);
    }
}

const MOVING_GOURD: &str = "enemy_2106_dyremy";
pub(in crate::rlv2) const SCULPTURE: &str = "trap_222_rgdysm";
const CHESS_PIECE: &str = "trap_226_dychss";

pub(in crate::rlv2) fn record_battle_loot(
    facts: &mut super::super::rogue_5_mechanics::Rogue5BattleFacts,
    traps: [Option<&str>; 3],
    actor: &str,
    event: &str,
    count: i64,
) -> bool {
    if let Some(index) = traps.iter().position(|id| *id == Some(actor) && actor == event) {
        facts.gourd_kills[index] = facts.gourd_kills[index].max(count);
        return true;
    }
    let target = match (actor, event) {
        (MOVING_GOURD, trap) if Some(trap) == traps[2] => &mut facts.moving_gourd_kills,
        (MOVING_GOURD, "rogue_thief_reach_exit") => &mut facts.gourd_escapes,
        (SCULPTURE, "rgdysm_get_coin") => &mut facts.sculpture_loot,
        (SCULPTURE, "rgdysm_still_alive") => &mut facts.sculptures_alive,
        _ => return false,
    };
    *target = (*target).max(count);
    true
}

pub(in crate::rlv2) fn settle_battle_loot(
    p: &mut crate::rlv2::battle::rewards::RewardPhase<'_, '_, '_>,
    earn: &mut Value,
) {
    let outcome = p.battle.outcome;
    let Some(facts) = outcome.rogue_5() else { return; };
    let player = &mut *p.player;
    let relics = held_buffs(p.pkg, &p.current);
    let active = super::super::rogue_5_copper::active_buffs(p.pkg, &p.current);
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
    let traps = super::super::battle::chest_traps(p.detail);
    for buff in relics
        .iter()
        .chain(&active)
        .filter(|buff| buff.key == "extra_gold_from_chest")
    {
        if let Some(index) = buff
            .text("id")
            .and_then(|id| traps.iter().position(|trap| *trap == Some(id.as_str())))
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
        run_counter_add(p.state, &["goldSpent"], loss);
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
        p.pushes.push(crate::rlv2::push::empty("rlv2BattleEventSimpleEvilTemple"));
    }
    for (index, count) in [(1, gold), (5, facts.sculpture_loot * 4)] {
        if count > 0 {
            p.groups.push(json!({"index": index, "done": 0, "items": [{"id": GOLD, "count": count, "sub": 0}]}));
        }
    }
}

pub(in crate::rlv2) fn tag_rewards(
    rewards: &mut Vec<Value>,
    loot: &mut Vec<Value>,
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
    rewards.append(loot);
    rewards.sort_by_key(|reward| reward["index"].as_i64());
}

pub(in crate::rlv2) fn duel_rewards(
    p: &mut crate::rlv2::battle::rewards::RewardPhase<'_, '_, '_>, won: bool,
) -> RuleResult<Vec<Value>> {
    let state = &mut *p.state;
    let pkg = p.pkg;
    let detail = p.detail;
    let current = &p.current;
    let snapshot = p.battle.snapshot;
    let group = p.battle.outcome.duel.group;
    let stage = snapshot["stage"].str_or_empty();
    let battle_id = snapshot["battleId"].str_or_empty();
    let doubles = matches!(stage, "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c" | "ro5_duel_4");
    let roll = |state: &mut PlayerState, source: &str| {
        random::keyed(state, current, "battle", &format!("duel|{battle_id}|{source}"))
    };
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
        (true, 3, _) => (0, 1 + rng_below(&mut SeededRng::new(roll(state, "count")), 2)),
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
                detail, roll(state, &format!("coin|{slot}")), false, coin_choices,
            )
            .into_iter()
            .enumerate()
            .map(|(sub, (id, _))| json!({"id": id, "count": 1, "sub": sub}))
            .collect(),
        );
    }
    for id in pick_n(roll(state, "extra-ticket"), &tickets, extra_tickets) {
        let id = super::super::battle_reward::recruit_ticket_variant(pkg, current, THEME, &id, "battle");
        reward(vec![json!({"id": id, "count": 1, "sub": 0})]);
    }
    if won && matches!(group, 2 | 3) {
        let relic_seed = roll(state, "relic");
        if let Some(id) = rogue_5_mechanics::pick_relics(state, detail, current, false, relic_seed, 1)?.first() {
            reward(vec![json!({"id": id, "count": 1, "sub": 0})]);
        }
    }
    let choices: Vec<_> = pick_n(roll(state, "tickets"), &tickets, 2)
        .into_iter()
        .enumerate()
        .map(|(sub, id)| json!({"id": id, "count": 1, "sub": sub}))
        .collect();
    if !choices.is_empty() {
        let mut choice_group = vec![json!({"index": 0, "done": 0, "items": choices})];
        super::super::battle_reward::append_recruit_ticket_rewards(
            state, pkg, detail, current, p.battle, &mut choice_group,
        )?;
        rewards.extend(choice_group);
    }
    Ok(rewards)
}
