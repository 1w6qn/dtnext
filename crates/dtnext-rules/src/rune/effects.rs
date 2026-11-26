//! 将 2019 年目录的合约数值映射到后续经典危机合约仍在使用的客户端 RuneData。

use serde_json::{json, Value};

use super::Rune;

// ProfessionCategory，见客户端 Torappu.Common。
const WARRIOR: i64 = 1;
const SNIPER: i64 = 2;
const TANK: i64 = 4;
const MEDIC: i64 = 8;
const SUPPORT: i64 = 16;
const CASTER: i64 = 32;
const SPECIAL: i64 = 64;
const TOKEN: i64 = 128;
const PIONEER: i64 = 512;
const RANGED: i64 = SNIPER | MEDIC | SUPPORT | CASTER;
const MELEE: i64 = WARRIOR | TANK | SPECIAL | PIONEER;
const OPERATORS: i64 = RANGED | MELEE;
const FRIENDLY_UNITS: i64 = OPERATORS | TOKEN;

fn number(key: &str, value: f64) -> Value {
    json!({"key": key, "value": value, "valueStr": null})
}

fn string(key: &str, value: &str) -> Value {
    json!({"key": key, "value": 0, "valueStr": value})
}

fn modifier(key: &str, profession_mask: i64, blackboard: &[Value]) -> Value {
    json!({
        "key": key,
        "selector": {
            "professionMask": profession_mask,
            "buildableMask": if profession_mask == 0 { 0 } else { 3 },
        },
        "blackboard": blackboard,
    })
}

fn target_enemy(key: &str, enemies: &str, mut blackboard: Vec<Value>) -> Value {
    blackboard.push(string("enemy", enemies));
    modifier(key, 0, &blackboard)
}

fn locations(description: &str, count: usize) -> Option<String> {
    let (_, coordinates) = description.split_once("如下：<br/>")?;
    let points: Vec<_> = coordinates
        .strip_prefix('(')?
        .strip_suffix(')')?
        .split(")(")
        .collect();
    if points.len() != count {
        return None;
    }
    let coordinates: Option<Vec<_>> = points
        .into_iter()
        .map(|point| {
            let (row, col) = point.split_once(',')?;
            let row = row.parse::<u16>().ok()?;
            let col = col.parse::<u16>().ok()?;
            Some(format!("({row},{col})"))
        })
        .collect();
    Some(coordinates?.join("|"))
}

pub(super) fn packed_runes(rune: &Rune) -> Vec<Value> {
    decode(rune).unwrap_or_default()
}

fn decode(rune: &Rune) -> Option<Vec<Value>> {
    let family = rune
        .key
        .rsplit_once('_')
        .filter(|(_, level)| matches!(*level, "1" | "2" | "3"))
        .map_or(rune.key.as_str(), |(family, _)| family);
    let mut magnitudes = rune
        .description
        .split(|ch: char| !ch.is_ascii_digit())
        .filter_map(|value| value.parse::<u16>().ok())
        .map(f64::from);
    let first = magnitudes.next();
    let second = magnitudes.next();
    let third = magnitudes.next();
    let increase = |attribute: &str, rate: f64| number(attribute, 1.0 + rate / 100.0);
    let decrease = |attribute: &str, rate: f64| number(attribute, 1.0 - rate / 100.0);
    let friendly = |key, attributes: &[Value]| modifier(key, FRIENDLY_UNITS, attributes);
    let global = |key, attributes: &[Value]| modifier(key, 0, attributes);
    let exclude = |mask| modifier("char_exclude", mask, &[]);
    let cost = |mask, scale| modifier("char_cost_mul", mask, &[number("scale", scale)]);

    let effect = match family {
        "buff_char_atk" => friendly("char_attribute_mul", &[increase("atk", first?)]),
        "buff_char_attackspeed" => {
            friendly("char_attribute_add", &[number("attack_speed", first?)])
        }
        "buff_char_hpdef" => friendly(
            "char_attribute_mul",
            &[increase("def", first?), increase("max_hp", second?)],
        ),
        "buff_char_respawntime" => modifier(
            "char_respawntime_mul",
            OPERATORS,
            &[decrease("scale", first?)],
        ),
        "buff_char_skillcd" => {
            modifier("char_skill_cd_mul", OPERATORS, &[decrease("scale", first?)])
        }
        "char_atk" => friendly("char_attribute_mul", &[decrease("atk", first?)]),
        "char_def" => friendly("char_attribute_mul", &[decrease("def", first?)]),
        "char_hp" => friendly("char_attribute_mul", &[decrease("max_hp", first?)]),
        "char_cost_casterhealer" => cost(CASTER | MEDIC, first?),
        "char_cost_guarddefender" => cost(WARRIOR | TANK, first?),
        "char_cost_healerdefender" => cost(MEDIC | TANK, first?),
        "char_exclude_casterdefender" => exclude(CASTER | TANK),
        "char_exclude_casterhealer" => exclude(CASTER | MEDIC),
        "char_exclude_defenderguard" => exclude(TANK | WARRIOR),
        "char_exclude_healerdefender" => exclude(MEDIC | TANK),
        "char_exclude_melee" => exclude(MELEE),
        "char_exclude_ranged" => exclude(RANGED),
        "char_exclude_snipercaster" => exclude(SNIPER | CASTER),
        "enemy_atk" => global("enemy_attribute_mul", &[increase("atk", first?)]),
        "enemy_def" => global("enemy_attribute_mul", &[increase("def", first?)]),
        "enemy_hp" => global("enemy_attribute_mul", &[increase("max_hp", first?)]),
        "enemy_movespeed" => global("enemy_attribute_mul", &[increase("move_speed", first?)]),
        "enemy_attackspeed" => global("enemy_attribute_add", &[number("attack_speed", first?)]),
        "enemy_attackradius" => global("enemy_attackradius_mul", &[increase("scale", first?)]),
        "enemy_bombd" => target_enemy(
            "enemy_attribute_mul",
            "enemy_1040_bombd",
            vec![increase("max_hp", first?), increase("atk", second?)],
        ),
        "enemy_reveng" => {
            let mut attributes = vec![increase("def", first?), increase("max_hp", second?)];
            if let Some(attack) = third {
                attributes.push(increase("atk", attack));
            }
            target_enemy(
                "enemy_attribute_mul",
                "enemy_1025_reveng|enemy_1025_reveng_2",
                attributes,
            )
        }
        "enemy_ncbow" => {
            let leader = "enemy_1003_ncbow_2";
            return Some(vec![
                target_enemy(
                    "enemy_attribute_mul",
                    leader,
                    vec![increase("max_hp", first?)],
                ),
                target_enemy(
                    "enemy_attribute_add",
                    leader,
                    vec![number("attack_speed", second?)],
                ),
            ]);
        }
        "enemy_haxe" => {
            let militant = "enemy_1035_haxe";
            // 2019 关卡使用 0 级武装人员，原始敌人数据库的基础法抗为 30。
            return Some(vec![
                target_enemy(
                    "enemy_attribute_mul",
                    militant,
                    vec![increase("max_hp", first?), increase("atk", second?)],
                ),
                target_enemy(
                    "enemy_attribute_add",
                    militant,
                    vec![number("magic_resistance", third? - 30.0)],
                ),
                target_enemy("enemy_weight_add", militant, vec![number("value", 2.0)]),
            ]);
        }
        "global_costrecovery" => {
            // 客户端乘的是自然回费间隔，使用速率的倒数。
            let scale = 100.0 / (100.0 - first?);
            global("global_cost_recovery_mul", &[number("scale", scale)])
        }
        "global_forbidloc" => global(
            "global_forbid_location",
            &[string(
                "location",
                &locations(&rune.description, first? as usize)?,
            )],
        ),
        "global_lifepoint" => global("global_lifepoint", &[number("value", first?)]),
        "global_pcharnum" => {
            // 这两种合约仅出现在无人危楼，历史关卡的基础部署上限为 8。
            global(
                "global_placable_char_num_add",
                &[number("value", first? - 8.0)],
            )
        }
        "global_squadnum" => global("global_squad_num_limit", &[number("value", first?)]),
        _ => return None,
    };
    Some(vec![effect])
}
