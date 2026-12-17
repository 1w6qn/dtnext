//! 水月与深蓝之树常规行动的累进难度。
use super::super::*;

use super::super::caerula_progress::{THEME, display, run_development};

pub(in crate::rlv2) fn grade(current: &Value) -> i64 {
    if current["game"]["theme"].as_str() != Some(THEME)
        || current["game"]["mode"].as_str() != Some("NORMAL")
    {
        return 0;
    }
    current["game"]["modeGrade"].as_i64().unwrap_or(0)
}

pub(in crate::rlv2) fn opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let grade = grade(current);
    let mut pushes = Vec::new();
    let light = 100 - 15 * (i64::from(grade >= 6) + i64::from(grade >= 10));
    if light < 100 {
        current["module"]["san"]["sanity"] = json!(light);
        pushes.push(push::message("rlv2SanRangeChg", json!({"sanAfter":light,"sanBefore":100})));
    }
    let relic = if grade >= 16 {
        "rogue_2_relic_fight_159"
    } else if current["game"]["mode"].as_str() == Some("EASY") {
        "rogue_2_relic_grace_52"
    } else {
        return Ok(pushes);
    };
    gain_exploration_relic(state, pkg, current, THEME, relic, now)?;
    pushes.push(push::random_relic(relic));
    Ok(pushes)
}

pub(in crate::rlv2) fn enter_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    zone: i64,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    super::super::caerula_progress::note_zone(state, current, zone)?;
    let mut module = current["module"].take();
    grant_floor_dice(pkg, current, &mut module);
    current["module"] = module;
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME);
    let mut mutation = false;
    if held_buffs(pkg, current).any(|buff| buff.key == "zone_into_mutation") {
        if let Some(detail) = detail.as_ref() {
            super::super::dice::grant_immediate_mutation(state, detail, current, now, &format!("relic-mutation|{zone}"))?;
            mutation = true;
        }
    }
    if mutation {
        state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
        super::super::caerula_progress::note_symbols(state, current)?;
    }
    if zone != 3 || grade(current) < 2 {
        return Ok(Vec::new());
    }
    let expansion = detail.as_ref().and_then(|detail| scrap::row(detail, "Enrolls", "rogue_2_enroll_2"))
        .and_then(|row| row.i64("EnrollTime")).is_some_and(|start| now >= start);
    let candidates: Vec<_> = (1..=6)
        .filter(|&n| n != 4 || expansion)
        .map(|n| format!("rogue_2_relic_curse_{n}"))
        .filter(|id| !has_relic(current, id))
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut rng = SeededRng::new(seed(now, THEME, "pure_curse_gift"));
    let relic = &candidates[(rng.next_f64() * candidates.len() as f64) as usize];
    gain_exploration_relic(state, pkg, current, THEME, relic, now)?;
    if relic == "rogue_2_relic_curse_3" {
        if let Some(detail) = detail.as_ref() {
            super::super::dice::grant_immediate_mutation(state, detail, current, now, relic)?;
            state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
            super::super::caerula_progress::note_symbols(state, current)?;
        }
    }
    Ok(vec![push::random_relic(relic)])
}

pub(in crate::rlv2) fn grant_floor_dice(pkg: &Package, current: &Value, module: &mut Value) {
    let dice: i64 = band_buffs(pkg, current)
        .filter(|buff| buff.key == "zone_into_reward")
        .filter(|buff| buff.text("id").as_deref() == Some("rogue_2_dice"))
        .filter_map(|buff| buff.num("count"))
        .map(|n| n as i64)
        .sum();
    if dice > 0 {
        let before = module["dice"]["count"].as_i64().unwrap_or(0);
        module["dice"]["count"] = json!(before.saturating_add(dice));
    }
}

fn has_relic(current: &Value, id: &str) -> bool {
    current["inventory"]["relic"]
        .as_object()
        .is_some_and(|relics| relics.values().any(|row| row["id"].as_str() == Some(id)))
}

pub(in crate::rlv2) fn battle_runes(state: &mut PlayerState, pkg: &Package, zone: i64) -> Vec<Value> {
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let grade = grade(&current);
    let unlocked = run_development(state);
    let vals = |id| display(pkg, unlocked.as_ref(), id);
    let mut runes = Vec::new();
    if let Some(card) = battle_dice_card(pkg, &current) {
        let count = battle_dice_limit(pkg, &current);
        runes.push(json!({"key":"misc_insert_token_card","blackboard":[
            {"key":"token_key","valueStr":card},number("level",1.0),number("skill",0.0),number("cnt",count as f64)
        ]}));
    }
    for buff in held_buffs(pkg, &current).filter(|buff| {
        matches!(
            buff.key.as_str(),
            "char_attribute_mul"
                | "char_attribute_add"
                | "level_char_limit_add"
                | "global_buff_normal"
                | "global_buff_stack"
                | "enemy_attribute_add"
                | "enemy_attribute_mul"
        )
    }) {
        let board: Vec<_> = buff
            .entries
            .into_iter()
            .map(|(key, value, text)| json!({"key":key,"value":value,"valueStr":text}))
            .collect();
        runes.push(json!({"key":buff.key,"blackboard":board}));
    }
    for (attr, id) in [
        ("atk", "display_bat_attack"),
        ("def", "display_bat_def"),
        ("max_hp", "display_bat_max_hp"),
    ] {
        let value = vals(id);
        if value > 0 {
            runes.push(
                json!({"key":"char_attribute_mul","blackboard":[number(attr,value as f64/100.0)]}),
            );
        }
    }
    let deploy = vals("display_bat_char_limit");
    if deploy > 0 {
        runes.push(
            json!({"key":"level_char_limit_add","blackboard":[number("value",deploy as f64)]}),
        );
    }
    if grade >= 1 {
        let pct = if grade >= 13 {
            1.45
        } else if grade >= 8 {
            1.30
        } else {
            1.15
        };
        runes.push(global(
            "rogue_2_ep_damage_scale",
            "ep_damage_scale",
            pct,
            None,
        ));
    }
    if grade >= 3 {
        let resistance = if grade >= 12 { 20 } else { 10 };
        runes.push(json!({"key":"enemy_attribute_add","blackboard":[number("magic_resistance",resistance as f64)]}));
    }
    if grade >= 5 {
        runes.push(global("enemy_atk_down", "atk", 1.15, Some("BOSS")));
        runes.push(global("enemy_def_down", "def", 1.15, Some("BOSS")));
    }
    if grade >= 7 {
        runes.push(global("enemy_move_speed_down", "move_speed", 1.15, None));
    }
    if grade >= 9 {
        runes.push(global(
            "enemy_attack_speed_down",
            "attack_speed",
            15.0,
            None,
        ));
    }
    if grade >= 11 {
        runes.push(global(
            "enemy_max_hp_down",
            "max_hp",
            1.20,
            Some("ELITE|BOSS"),
        ));
    }
    if grade >= 14 {
        runes.push(json!({"key":"level_char_limit_add","blackboard":[number("value",-1.0)]}));
    }
    if grade >= 15 {
        for (key, attr) in [
            ("enemy_atk_down", "atk"),
            ("enemy_def_down", "def"),
            ("enemy_max_hp_down", "max_hp"),
        ] {
            runes.push(global(key, attr, 1.20, Some("ELITE|BOSS")));
        }
    }
    if grade >= 18 {
        // PC 客户端模板在敌人登场时生效，自行筛选精英和领袖，并按目标计时。
        runes.push(json!({"key":"global_buff_normal","blackboard":[
            {"key":"key","valueStr":"rogue_2_enroll_3_difficulty_18"},
            number("duration", 20.0),
            number("atk", 0.30),
            number("damage_resistance", 0.50),
        ]}));
    }
    if grade > 0 {
        let attack = if grade >= 16 { 20 } else { grade };
        let health = match grade {
            18 => 30,
            17 => 25,
            _ => attack,
        };
        // 抓包每个楼层重复一组倍率，客户端逐组叠乘。
        let layers = if zone == 7 {
            crate::ext::ext_get(state, &["rlv2", "portal", "hidden", "7"])
                .and_then(|origin| origin["returnZone"].as_i64())
                .unwrap_or(5)
        } else {
            zone
        }
        .clamp(1, 6);
        for _ in 0..layers {
            runes.push(global(
                "enemy_atk_down",
                "atk",
                1.0 + attack as f64 / 100.0,
                None,
            ));
            runes.push(global(
                "enemy_max_hp_down",
                "max_hp",
                1.0 + health as f64 / 100.0,
                None,
            ));
        }
    }
    runes
}

// 战斗卡、预投结果及实际结算共用分队配置的总次数，并非额外增加的次数。
pub(in crate::rlv2) fn battle_dice_limit(pkg: &Package, current: &Value) -> i64 {
    band_buffs(pkg, current)
        .filter(|buff| buff.key == "battle_dice_up")
        .filter_map(|buff| buff.num("count"))
        .map(|count| count as i64)
        .max()
        .unwrap_or(1)
}

pub(in crate::rlv2) fn battle_dice_card(pkg: &Package, current: &Value) -> Option<String> {
    let id = current["module"]["dice"]["id"]
        .as_str()
        .unwrap_or("rogue_2_dice_1");
    let dice = pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?.table("Dice")?;
    let card = scrap::row(&dice, "Dice", id)?.str("BattleDiceId")?;
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
    scrap::row(&detail, "Traps", card)?
        .str("TrapId")
        .map(str::to_owned)
}

pub(in crate::rlv2) fn band_buffs<'a>(
    pkg: &'a Package,
    current: &'a Value,
) -> impl Iterator<Item = RelicBuff> + 'a {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(|instance| instance["id"].as_str())
        .filter(|id| id.starts_with("rogue_2_band_"))
        .flat_map(move |id| relic_buffs(pkg, THEME, id).unwrap_or_default())
}

pub(in crate::rlv2) fn held_buffs<'a>(
    pkg: &'a Package,
    current: &'a Value,
) -> impl Iterator<Item = RelicBuff> + 'a {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(|instance| instance["id"].as_str())
        .flat_map(move |id| relic_buffs(pkg, THEME, id).unwrap_or_default())
}

fn number(key: &str, value: f64) -> Value {
    json!({"key":key,"value":value})
}

fn global(key: &str, attr: &str, value: f64, selector: Option<&str>) -> Value {
    let mut board = vec![json!({"key":"key","valueStr":key}), number(attr, value)];
    if let Some(selector) = selector {
        board.push(json!({"key":"selector.enemy_level_type","valueStr":selector}));
    }
    json!({"key":"global_buff_normal","blackboard":board})
}
