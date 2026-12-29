pub(crate) mod finish;
mod layers;
mod loot;
mod rewards;
pub(crate) mod start;
mod wrath;

use layers::change_layers;
pub(crate) use layers::{
    advance_battle_layers, advance_winning_layers, failure_protection, finish_band_node,
    record_hp_cost, update_copper_owned,
};
use loot::CHESS_PIECE;
pub(crate) use loot::{record_battle_loot, SCULPTURE, settle_battle_loot};
pub(crate) use rewards::{
    append_gold, apply_bonus, base_rewards, duel_rewards, exp_bonus, level_rewards, tag_rewards,
};
pub(super) use rewards::battle_coin_options;
use wrath::wrath_runes;
pub(crate) use wrath::wrath_on_nonbattle_entry;

use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::runes::Runes;
use crate::*;

const THEME: &str = "rogue_5";
const GOLD: &str = "rogue_5_gold";
const EXP: &str = "rogue_5_exp";

fn held_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    content::inventory_buffs(pkg, current, THEME, false).collect()
}

/// Called only after the validated transition into an actual sky visit.
pub(crate) fn on_enter_sky(pkg: &Package, current: &mut Value) {
    crate::battle::layers::advance(pkg, current, THEME, "layer_teleport_in", |_, _| Some(1));
}

/// The caller has accepted this choice from its actual pending scene. Only
/// the held slot named by the package's upgrade list changes; nothing is reissued.
pub(crate) fn record_choice_layers(
    pkg: &Package, current: &mut Value, scene_id: &str, choice_id: &str,
) -> bool {
    if current["game"]["theme"].as_str() != Some(THEME) { return false; }
    let Some(detail) = pkg.rogue_detail(THEME) else { return false; };
    if detail.dict_record("ChoiceScenes", scene_id).is_none()
        || detail.dict_record("Choices", choice_id).is_none()
    {
        return false;
    }
    crate::battle::layers::advance(pkg, current, THEME, "layer_select_choice", |_, buff| {
        buff.label_value("choices")?.split(',').any(|id| id.trim() == choice_id).then_some(1)
    })
}

pub(crate) fn battle_recovery(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    earn: &mut Value,
) {
    let relics = held_buffs(pkg, current);
    let coins = crate::rogue_5_copper::active_buffs(pkg, current);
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
    collection::nonbattle_hp_loss(state, THEME, -hp);
    let shield = crate::rogue_5_copper::gain_count(pkg, current, "rogue_5_shield", shield);
    add_property_i64(player, "shield", shield);
    for (key, count) in [("hp", hp), ("shield", shield)] {
        earn[key] = json!(earn[key].as_i64().unwrap_or(0) + count);
    }
}

pub(crate) fn confirm_divine_draw(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    draw: &Value,
    now: i64,
) -> RuleResult {
    let slots = some_or!(draw["copper"].as_array(), return Ok(()));
    let lucky = crate::rogue_5_copper::lucky_counts(pkg, current, Some(slots), false);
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
    let coins = crate::rogue_5_copper::newly_drawn_buffs(pkg, current, draw);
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
        let cost = crate::battle::player_level_table(&detail)?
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

pub(crate) fn battle_runes(pkg: &Package, current: &Value, stage: &str, zone: i64) -> RuleResult<Vec<Value>> {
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
