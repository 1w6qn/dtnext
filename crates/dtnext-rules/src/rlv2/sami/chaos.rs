use super::super::*;

const THEME: &str = "rogue_3";
const PURIFY: &str = "rogue_3_chaos_purify";

fn module(pkg: &Package) -> Option<Record<'_>> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)
}

fn grade(current: &Value) -> i64 {
    current["game"]["modeGrade"].as_i64().unwrap_or(0)
}

fn chaos_ranges(chaos: &Record<'_>, mode: &str, grade: i64) -> Option<Vec<(i64, i64, i64)>> {
    let key = match (mode, grade) {
        ("CHALLENGE", _) => "rule_3",
        (_, 1..) => "rule_2",
        _ => "rule_1",
    };
    let rules = chaos.list("LevelInfoDict")?;
    let rows = rules.find_by_str("Key", key)?
        .list("Value")?;
    let mut ranges: Vec<_> = (0..rows.len())
        .filter_map(|i| {
            let row = rows.table(i)?;
            let bounds = row.table("Value")?;
            Some((
                row.i64("Key")?,
                bounds.i64("ChaosLevelBeginNum")?,
                bounds.i64("ChaosLevelEndNum")?,
            ))
        })
        .filter(|&(level, begin, end)| level > 0 && begin > 0 && end > begin)
        .collect();
    ranges.sort_unstable_by_key(|row| row.0);
    let first_begin = ranges.first()?.1;
    ranges.insert(0, (0, 0, first_begin));
    Some(ranges)
}

pub(in crate::rlv2) fn initial_threshold(pkg: &Package, mode: &str, grade: i64) -> i64 {
    module(pkg)
        .and_then(|module| module.table("Chaos"))
        .and_then(|chaos| chaos_ranges(&chaos, mode, grade))
        .and_then(|rows| rows.first().map(|row| row.2))
        .unwrap_or(4)
}

struct Paradigm<'a> {
    id: &'a str,
    next: Option<&'a str>,
    previous: Option<&'a str>,
}

fn paradigms<'a>(chaos: &Record<'a>) -> Vec<Paradigm<'a>> {
    let Some(rows) = chaos.list("ChaosDatas") else {
        return Vec::new();
    };
    (0..rows.len())
        .filter_map(|i| {
            let entry = rows.table(i)?;
            let row = entry.table("Value")?;
            Some(Paradigm {
                id: entry.str("Key")?,
                next: row.str("NextChaosId").filter(|id| !id.is_empty()),
                previous: row.str("PrevChaosId").filter(|id| !id.is_empty()),
            })
        })
        .collect()
}

fn rng_for(current: &Value, salt: &str) -> SeededRng {
    let ts = current["game"]["start"].as_i64().unwrap_or(0);
    let zone = &current["player"]["cursor"]["zone"];
    let position = &current["player"]["cursor"]["position"];
    SeededRng::new(seed(ts, THEME, &format!("{zone}|{position}|{salt}")))
}

fn pick<'a, T>(candidates: &'a [T], rng: &mut SeededRng) -> Option<&'a T> {
    candidates.get((rng.next_f64() * candidates.len() as f64) as usize)
}

fn next_paradigm<'a>(
    data: &[Paradigm<'a>],
    list: &[String],
    slots: usize,
    predict: &str,
    rng: &mut SeededRng,
) -> Option<(Option<usize>, &'a str)> {
    let mut choices: Vec<_> = list
        .iter()
        .enumerate()
        .filter_map(|(index, id)| {
            Some((Some(index), data.iter().find(|entry| entry.id == id)?.next?))
        })
        .collect();
    if list.len() < slots {
        choices.extend(
            data.iter()
                .filter(|entry| {
                    entry.previous.is_none()
                        && !list
                            .iter()
                            .any(|id| id == entry.id || entry.next == Some(id.as_str()))
                })
                .map(|entry| (None, entry.id)),
        );
    }
    choices
        .iter()
        .find(|entry| entry.1 == predict)
        .or_else(|| pick(&choices, rng))
        .copied()
}

pub(in crate::rlv2) fn change(current: &mut Value, pkg: &Package, delta: i64) {
    let Some(data) = module(pkg).and_then(|module| module.table("Chaos")) else {
        return;
    };
    let mode = current["game"]["mode"].as_str().unwrap_or_default();
    let Some(ranges) = chaos_ranges(&data, mode, grade(current)) else {
        return;
    };
    let slots = data
        .table("ModuleConsts")
        .and_then(|c| c.i64("MaxChaosSlot"))
        .unwrap_or(4);
    let data = paradigms(&data);
    let mut rng = rng_for(current, &format!("chaos|{delta}"));
    let Some(chaos) = current
        .pointer_mut("/module/chaos")
        .filter(|c| c.is_object())
    else {
        return;
    };
    let before = chaos["value"].as_i64().unwrap_or(0).max(0);
    let value = before.saturating_add(delta).max(0);
    let previous_level = chaos["level"]
        .as_i64()
        .unwrap_or(0)
        .clamp(0, ranges.len() as i64 - 1);
    let (level, _, end) = ranges
        .iter()
        .rev()
        .find(|row| value >= row.1)
        .copied()
        .unwrap_or(ranges[0]);
    let mut list: Vec<_> = chaos["chaosList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut predict = chaos["predict"].as_str().unwrap_or_default().to_owned();
    let mut changed = Vec::new();
    for _ in previous_level..level {
        let Some((index, id)) = next_paradigm(&data, &list, slots as usize, &predict, &mut rng)
        else {
            break;
        };
        match index {
            Some(index) => list[index] = id.to_owned(),
            None => list.push(id.to_owned()),
        }
        if predict == id {
            predict.clear();
        }
        changed.push(id.to_owned());
    }
    for remaining_level in (level..previous_level).rev() {
        let choices: Vec<_> = list
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let entry = data.iter().find(|entry| entry.id == id)?;
                // 深化也占一个坍缩等级；回落时先保证四个槽位能容纳剩余等级。
                (entry.previous.is_some()
                    || list.len().saturating_sub(1) * 2 >= remaining_level as usize)
                    .then_some((index, entry))
            })
            .collect();
        let Some(&(index, entry)) = pick(&choices, &mut rng) else {
            break;
        };
        if let Some(old) = entry.previous {
            list[index] = old.to_owned();
            changed.push(old.to_owned());
        } else {
            let id = list.remove(index);
            if let Some(predicted) = data.iter().find(|entry| entry.id == predict) {
                if predicted.previous == Some(id.as_str()) {
                    predict = id.clone();
                }
            }
            changed.push(id);
        }
    }
    if delta != 0 {
        chaos["deltaChaos"] = json!({"dValue":value-before,"preLevel":previous_level,"afterLevel":level,"dChaos":changed});
    }
    chaos["value"] = json!(value);
    chaos["level"] = json!(level);
    chaos["curMaxValue"] = json!(end);
    chaos["chaosList"] = json!(list);
    chaos["predict"] = json!(predict);
}

pub(in crate::rlv2) fn growth_reward(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value, before: i64,
) {
    if current["module"]["chaos"]["value"].as_i64().unwrap_or(0) <= before {
        return;
    }
    let gain: i64 = current["inventory"]["relic"].as_object().into_iter().flat_map(Map::values)
        .filter(|row| row["used"].as_bool() != Some(true))
        .filter_map(|row| row["id"].as_str())
        .flat_map(|id| relic_buffs(pkg, THEME, id).into_iter().flatten())
        .filter(|buff| buff.key == "extra_gain_on_cost"
            && buff.text("id1").as_deref() == Some("rogue_3_chaos_purify")
            && buff.text("id2").as_deref() == Some("rogue_3_gold"))
        .filter_map(|buff| buff.num("gain").map(|value| value as i64))
        .sum();
    if gain > 0 {
        add_property_i64(player, "gold", gain);
        if player["state"] != "INIT" {
            run_counter_add(state, &["samiGold"], gain);
        }
    }
}

pub(in crate::rlv2) fn change_level(current: &mut Value, pkg: &Package, delta: i64) {
    let Some(chaos) = module(pkg).and_then(|module| module.table("Chaos")) else {
        return;
    };
    let mode = current["game"]["mode"].as_str().unwrap_or_default();
    let Some(ranges) = chaos_ranges(&chaos, mode, grade(current)) else {
        return;
    };
    let chaos = &current["module"]["chaos"];
    let level = chaos["level"].as_i64().unwrap_or(0);
    let value = chaos["value"].as_i64().unwrap_or(0);
    let target = level
        .saturating_add(delta)
        .clamp(0, ranges.len() as i64 - 1);
    if target != level {
        let (_, start, end) = ranges[target as usize];
        let new_value = if delta > 0 { start } else { end - 1 };
        change(current, pkg, new_value.saturating_sub(value));
    }
}

pub(in crate::rlv2) fn record_changes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    now: i64,
) -> Result<(), RuleError> {
    for id in current["module"]["chaos"]["chaosList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        super::super::sami_progress::mark_collected(state, pkg, "chaos", id, now)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn effective_vision_max(pkg: &Package, inventory: &Value) -> i64 {
    let base = exploration::vision_max(pkg, THEME).unwrap_or(6).max(0);
    inventory["relic"].as_object().into_iter().flat_map(|held| held.values())
        .filter_map(|relic| relic["id"].as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| {
            let buffs = relic_buffs(pkg, THEME, id)?;
            if !buffs.iter().any(|buff| buff.key == "vision_limitation_up") {
                return None;
            }
            buffs.iter().filter(|buff| buff.key == "layer_vision")
                .filter_map(|buff| buff.num("max"))
                .filter(|&max| max.is_finite() && max.fract() == 0.0 && max <= f64::from(i32::MAX))
                .map(|max| max as i64)
                .max()
        })
        .fold(base, i64::max)
}

pub(in crate::rlv2) fn sync_vision_cap(current: &mut Value, pkg: &Package) {
    let max = effective_vision_max(pkg, &current["inventory"]);
    let value = exploration::vision_value(&current["module"]);
    exploration::set_vision_value(&mut current["module"], value, Some(max));
}

pub(in crate::rlv2) fn change_vision(current: &mut Value, pkg: &Package, delta: i64) {
    let max = effective_vision_max(pkg, &current["inventory"]);
    let before = exploration::vision_value(&current["module"]);
    let value = before.saturating_add(delta).clamp(0, max);
    exploration::set_vision_value(&mut current["module"], value, Some(max));
    if value >= before {
        return;
    }
    let damage = if has_paradigm(current, "rogue_3_chaos_8_a") {
        2
    } else {
        i64::from(has_paradigm(current, "rogue_3_chaos_8"))
    };
    if damage > 0 {
        let hp = &mut current["player"]["property"]["hp"];
        for key in ["current", "max"] {
            hp[key] = json!(hp[key].as_i64().unwrap_or(1).saturating_sub(damage).max(1));
        }
    }
}

fn has_relic(current: &Value, id: &str) -> bool {
    current["inventory"]["relic"]
        .as_object()
        .is_some_and(|relics| {
            relics
                .values()
                .any(|relic| relic["id"].as_str() == Some(id))
        })
}

fn has_paradigm(current: &Value, id: &str) -> bool {
    current["module"]["chaos"]["chaosList"]
        .as_array()
        .is_some_and(|list| list.iter().any(|entry| entry.as_str() == Some(id)))
}

pub(in crate::rlv2) fn random_totem(current: &Value, pkg: &Package, salt: &str) -> Option<String> {
    let data = module(pkg)?.table("TotemBuff")?.list("TotemBuffDatas")?;
    let options: Vec<_> = (0..data.len())
        .filter_map(|i| {
            let entry = data.table(i)?;
            let id = entry.str("Key")?;
            let row = entry.table("Value")?;
            (row.i64("Color").unwrap_or(0) > 0 && !id.contains("_boss")).then_some(id)
        })
        .collect();
    pick(&options, &mut rng_for(current, salt)).map(|id| (*id).to_owned())
}

pub(in crate::rlv2) fn totem_affix(current: &Value, pkg: &Package, index: &str) -> Option<String> {
    let chance = match grade(current) {
        3..=9 => 0.05 + (grade(current) - 3) as f64 * 0.025,
        10.. => 0.20,
        _ => return None,
    };
    let mut rng = rng_for(current, &format!("totem-affix|{index}"));
    if rng.next_f64() >= chance {
        return None;
    }
    let data = module(pkg)?.table("TotemBuff")?.list("SubBuffs")?;
    let ids: Vec<_> = (0..data.len())
        .filter_map(|i| data.table(i)?.str("Key"))
        .collect();
    pick(&ids, &mut rng).map(|id| (*id).to_owned())
}

pub(in crate::rlv2) fn take_prediction(current: &mut Value) -> Option<String> {
    if current["module"]["chaos"]["predict"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    current
        .pointer_mut("/module/totem/predictTotemId")?
        .take()
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

pub(in crate::rlv2) fn enter_zone(current: &mut Value, pkg: &Package, zone: i64) {
    if current["game"]["theme"].as_str() != Some(THEME) || !(1..=7).contains(&zone) {
        return;
    }
    let grade = grade(current);
    if grade >= 12 && matches!(zone, 1 | 3 | 5) {
        change_vision(current, pkg, -1);
    }
    if has_relic(current, "rogue_3_band_13") && (2..=6).contains(&zone) {
        change_vision(current, pkg, 2);
    }
    let added = if (2..=6).contains(&zone) {
        3 + if grade >= 15 { zone - 2 } else { 0 }
    } else {
        0
    };
    change(current, pkg, added);
    match sami_modes::investigation(current) {
        Some(11) => change_vision(current, pkg, -2),
        Some(13) if zone == 1 => change_level(current, pkg, 3),
        _ => {}
    }
    if current["module"]["chaos"]["level"].as_i64().unwrap_or(0) < 3
        || has_relic(current, "rogue_3_band_12")
    {
        current["module"]["chaos"]["predict"] = json!("");
        current["module"]["totem"]["predictTotemId"] =
            json!(random_totem(current, pkg, &format!("predict|{zone}")).unwrap_or_default());
    } else if let Some(data) = module(pkg).and_then(|module| module.table("Chaos")) {
        let slots = data
            .table("ModuleConsts")
            .and_then(|c| c.i64("MaxChaosSlot"))
            .unwrap_or(4);
        let list: Vec<_> = current["module"]["chaos"]["chaosList"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let old = current["module"]["chaos"]["predict"]
            .as_str()
            .unwrap_or_default();
        let next = next_paradigm(
            &paradigms(&data),
            &list,
            slots as usize,
            old,
            &mut rng_for(current, &format!("predict|{zone}")),
        )
        .map(|(_, id)| id)
        .unwrap_or_default();
        current["module"]["chaos"]["predict"] = json!(next);
        current["module"]["totem"]["predictTotemId"] = Value::Null;
    }
}

fn count_buff(pkg: &Package, current: &Value, key: &str) -> i64 {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.values())
        .filter_map(|relic| relic_buffs(pkg, THEME, relic["id"].as_str()?))
        .flatten()
        .filter(|buff| buff.key == key && buff.text("id").as_deref() == Some(PURIFY))
        .filter_map(|buff| buff.num("count").map(|count| count as i64))
        .sum()
}

pub(in crate::rlv2) fn battle_result(current: &mut Value, pkg: &Package, perfect: bool) {
    let extra = if grade(current) >= 3 { 1 } else { 0 };
    let delta = if perfect {
        -count_buff(pkg, current, "gain_on_perfect")
    } else {
        1 + extra + i64::from(has_relic(current, "rogue_3_band_11"))
    };
    change(current, pkg, delta);
    current["module"]["chaos"]["lastBattleGain"] = json!(delta.max(0));
}

fn battle_rune(key: &str, values: &[(&str, f64)], prefab: Option<&str>) -> Value {
    let blackboard: Vec<_> = prefab
        .map(|prefab| json!({"key":"key","value":0,"valueStr":prefab}))
        .into_iter()
        .chain(
            values
                .iter()
                .map(|(key, value)| json!({"key":key,"value":value,"valueStr":null})),
        )
        .collect();
    json!({"key":key,"blackboard":blackboard})
}

pub(in crate::rlv2) fn battle_node(
    state: &mut PlayerState,
    map: &Value,
    zone: &str,
    index: &str,
) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "truth", zone, "nodes", index]).or_else(|| {
        map.pointer(&format!("/zones/{zone}/nodes/{index}"))
            .cloned()
    })
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, zone: i64) -> Vec<Value> {
    let difficulty = grade(current);
    let normal = current["game"]["mode"].as_str() == Some("NORMAL");
    let mut runes = Vec::new();
    if normal {
        let zone_level = if (1..=7).contains(&zone) {
            zone
        } else {
            current
                .pointer(&format!("/map/zones/{zone}/id"))
                .and_then(Value::as_str)
                .and_then(|id| {
                    id.strip_prefix("zone_s_")?
                        .split('_')
                        .next()?
                        .parse::<i64>()
                        .ok()
                })
                .unwrap_or(1)
        };
        let scale = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .and_then(|detail| detail.list("Difficulties"))
            .and_then(|rows| {
                rows.records()
                    .find(|row| row.i64("Grade").unwrap_or(0) == difficulty)
            })
            .and_then(|row| row.i64("BossValue"))
            .unwrap_or(0) as f64
            / 100.0;
        let atk = 1.0
            + if difficulty >= 5 { 0.05 } else { 0.0 }
            + if difficulty >= 10 { 0.10 } else { 0.0 }
            + if difficulty >= 15 { 0.10 } else { 0.0 };
        let hp = 1.0
            + if difficulty >= 5 { 0.05 } else { 0.0 }
            + if difficulty >= 14 { 0.05 } else { 0.0 }
            + if difficulty >= 15 { 0.10 } else { 0.0 };
        let def = 1.0
            + if difficulty >= 7 { 0.10 } else { 0.0 }
            + if difficulty >= 14 { 0.05 } else { 0.0 }
            + if difficulty >= 15 { 0.10 } else { 0.0 };
        if scale > 0.0 {
            for _ in 0..zone_level {
                for (attr, prefab) in [("atk", "enemy_atk_down"), ("max_hp", "enemy_max_hp_down")] {
                    runes.push(battle_rune(
                        "global_buff_normal",
                        &[(attr, 1.0 + scale)],
                        Some(prefab),
                    ));
                }
            }
        }
        for kind in ["NORMAL", "ELITE", "BOSS"] {
            let atk = atk
                + if kind == "ELITE" && difficulty >= 4 {
                    0.10
                } else {
                    0.0
                };
            let resistance = if difficulty >= 8 { 0.05 } else { 0.0 }
                + if kind == "BOSS" && difficulty >= 11 {
                    0.05
                } else {
                    0.0
                }
                + if kind != "NORMAL" && difficulty >= 13 {
                    0.05
                } else {
                    0.0
                };
            for (attr, prefab, v, base) in [
                ("atk", "enemy_atk_down", atk, 1.0),
                ("max_hp", "enemy_max_hp_down", hp, 1.0),
                ("def", "enemy_def_down", def, 1.0),
                (
                    "damage_resistance",
                    "enemy_damage_resistance[inf]",
                    resistance,
                    0.0,
                ),
            ] {
                if v > base {
                    let mut rune = battle_rune("global_buff_normal", &[(attr, v)], Some(prefab));
                    rune["blackboard"]
                        .as_array_mut()
                        .expect("战斗黑板")
                        .push(json!({"key":"selector.enemy_level_type","valueStr":kind}));
                    runes.push(rune);
                }
            }
        }
        if difficulty >= 9 {
            runes.push(battle_rune(
                "level_char_limit_add",
                &[("value", -1.0)],
                None,
            ));
        }
    }
    if has_relic(current, "rogue_3_relic_boss_2b") && zone != 6 {
        runes.push(battle_rune(
            "level_hidden_group_enable",
            &[],
            Some("bossrelic"),
        ));
    }
    if has_paradigm(current, "rogue_3_chaos_2_a") || has_paradigm(current, "rogue_3_chaos_2") {
        let deeper = has_paradigm(current, "rogue_3_chaos_2_a");
        runes.push(battle_rune(
            "global_buff_normal",
            &[
                ("cnt", if deeper { 8.0 } else { 4.0 }),
                ("attack_speed", if deeper { -75.0 } else { -50.0 }),
                ("rogue_3_blackfog[enemy].attack_speed", 0.0),
            ],
            Some("rogue_3_blackfog[random_tile]"),
        ));
    }
    if has_paradigm(current, "rogue_3_chaos_3") || has_paradigm(current, "rogue_3_chaos_3_a") {
        let deeper = has_paradigm(current, "rogue_3_chaos_3_a");
        let factor = if deeper { 1.2 } else { 1.15 };
        runes.push(battle_rune(
            "global_buff_normal",
            &[
                ("max_hp", factor),
                ("move_speed", factor),
                ("attack_speed", if deeper { 20.0 } else { 0.0 }),
            ],
            Some("enemy_attr_final[tag]"),
        ));
    }
    if has_paradigm(current, "rogue_3_chaos_7") || has_paradigm(current, "rogue_3_chaos_7_a") {
        let ratio = if has_paradigm(current, "rogue_3_chaos_7_a") {
            0.6
        } else {
            0.3
        };
        runes.push(battle_rune(
            "global_buff_normal",
            &[("hp_ratio", ratio)],
            Some("deploy_damage"),
        ));
    }
    if has_paradigm(current, "rogue_3_chaos_9_a") {
        runes.push(battle_rune(
            "global_buff_normal",
            &[("max_hp", 1.10)],
            Some("enemy_max_hp_down"),
        ));
    }
    if has_paradigm(current, "rogue_3_chaos_6_a") {
        runes.push(battle_rune(
            "level_cost_increase_time_mul",
            &[("scale", 1.0 / 0.6)],
            None,
        ));
    } else if has_paradigm(current, "rogue_3_chaos_6") {
        runes.push(battle_rune(
            "level_cost_increase_time_mul",
            &[("scale", 1.0 / 0.8)],
            None,
        ));
    }
    if has_paradigm(current, "rogue_3_chaos_10") || has_paradigm(current, "rogue_3_chaos_10_a") {
        runes.push(battle_rune(
            "char_ability_new",
            &[],
            Some("rogue_3_SetSpineColorBalck"),
        ));
        if has_paradigm(current, "rogue_3_chaos_10_a") {
            runes.push(battle_rune("char_cost_add", &[("value", 1.0)], None));
        }
    }
    if has_relic(current, "rogue_3_band_2") {
        runes.push(battle_rune("level_char_limit_add", &[("value", 2.0)], None));
    }
    if has_relic(current, "rogue_3_band_4") {
        runes.push(battle_rune(
            "char_attribute_mul",
            &[("atk", 0.15), ("max_hp", 0.15)],
            None,
        ));
    }
    match super::super::sami_story::portal_variation(current, &zone.to_string()) {
        Some("variation_1") => {
            runes.push(battle_rune(
                "char_attribute_mul",
                &[("atk", 0.3), ("max_hp", 0.3)],
                None,
            ));
            runes.push(battle_rune(
                "global_buff_normal",
                &[
                    ("cnt", 12.0),
                    ("attack_speed", -50.0),
                    ("rogue_3_blackfog[enemy].attack_speed", 0.0),
                ],
                Some("rogue_3_blackfog[random_tile]"),
            ));
        }
        Some("variation_2") => {
            runes.push(battle_rune("char_attribute_mul", &[("atk", -0.4)], None));
            // CheckDistance 的半径包含边界。取相邻的较小 f32，使恰好两格走增伤分支。
            let mut rune = battle_rune(
                "global_buff_normal",
                &[
                    ("range_radius", f64::from(2.0_f32.next_down())),
                    ("damage_resistance", -1.0),
                    ("physical", 1.0),
                    ("magical", 1.0),
                    ("pure", 1.0),
                    ("element", 1.0),
                ],
                Some("damage_scale[type]"),
            );
            rune["blackboard"]
                .as_array_mut()
                .expect("战斗符文黑板应为数组")
                .push(json!({"key":"selector.side","value":0,"valueStr":"enemy"}));
            runes.push(rune);
        }
        Some("variation_3") => {
            runes.push(battle_rune(
                "level_char_limit_add",
                &[("value", -4.0)],
                None,
            ));
            runes.push(battle_rune(
                "char_attribute_mul",
                &[("respawn_time", -0.8)],
                None,
            ));
        }
        Some("variation_4") => {
            runes.push(battle_rune("char_skill_cost_mul", &[("scale", 0.7)], None));
            runes.push(battle_rune("char_ability_new", &[], Some("AutoSkillTrigger")));
        }
        Some("variation_5") => {
            runes.push(battle_rune(
                "enemy_attribute_mul",
                &[("move_speed", -0.5)],
                None,
            ));
            runes.push(battle_rune(
                "enemy_attribute_add",
                &[
                    ("def", 800.0),
                    ("magic_resistance", 30.0),
                    ("mass_level", 1.0),
                ],
                None,
            ));
        }
        _ => {}
    }
    runes
}

fn effects(pkg: &Package, current: &Value, keys: &[&str]) -> Vec<(String, RelicBuff)> {
    let mut effects = Vec::new();
    for (slot, relic) in current["inventory"]["relic"].as_object().into_iter().flatten() {
        if relic["used"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = relic["id"].as_str() else { continue };
        for buff in relic_buffs(pkg, THEME, id).into_iter().flatten() {
            if keys.contains(&buff.key.as_str()) {
                effects.push((slot.clone(), buff));
            }
        }
    }
    effects.sort_by(|a, b| a.0.cmp(&b.0));
    effects
}

fn move_reward(
    pkg: &Package, current: &Value, buff: &RelicBuff, salt: &str,
) -> Option<(String, i64)> {
    let weights = buff.text("weights")?.split(',')
        .map(|text| text.parse::<usize>().ok()).collect::<Option<Vec<_>>>()?;
    let total = weights.iter().sum::<usize>();
    if total == 0 { return None; }
    let mut roll = rng_below(&mut rng_for(current, salt), total);
    let index = weights.iter().position(|weight| {
        if roll < *weight { return true; }
        roll -= *weight;
        false
    })?;
    let count = buff.text("counts")?.split(',').nth(index)?.parse().ok()?;
    let id = match buff.text("rewards")?.split(',').nth(index)? {
        "EMPTY" => return None,
        "pool_all_totem" => random_totem(current, pkg, &format!("totem|{salt}"))?,
        id => id.to_owned(),
    };
    Some((id, count))
}

pub(in crate::rlv2) fn node_rewards(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &mut Value,
    node_type: i64, x: i64, now: i64, event: i64,
) -> Result<(), RuleError> {
    let vision = exploration::vision_value(&current["module"]);
    let direction = current["player"]["cursor"]["position"]["x"].as_i64()
        .map(|old| if old == x { "VERTICAL" } else { "HORIZONTAL" });
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type).unwrap_or_default();
    let mut grants = Vec::new();
    if node_type == EV_PORTAL && sami_modes::investigation(current) == Some(4) {
        grants.push(("rogue_3_vision".to_owned(), 1));
    }
    for (slot, buff) in effects(pkg, current, &["move_reward", "condition_node_into_reward", "node_into_reward"]) {
        if let Some(id) = buff.text("condition_id") {
            let threshold = buff.num("condition_count").unwrap_or(0.0) as i64;
            if id != "rogue_3_vision" || !match buff.text("condition").as_deref() {
                Some("UPPER") => vision <= threshold,
                Some("LOWER") => vision >= threshold,
                _ => false,
            } {
                continue;
            }
        }
        if buff.key == "move_reward" {
            if direction.is_some() && buff.text("move_type").as_deref() == direction {
                let salt = format!("move|{event}|{slot}");
                grants.extend(move_reward(pkg, current, &buff, &salt));
            }
        } else if buff.text("node").is_some_and(|types| types.split(',').any(|ty| {
            ty == node || (ty == "NOBAT" && node_type != 0 && node_type & (7 | EV_BATTLE_SHOP | 134_217_728) == 0)
        })) {
            if let (Some(id), Some(count)) = (buff.text("id"), buff.num("count")) {
                grants.push((id, count as i64));
            }
        }
    }
    if !grants.is_empty() {
        let mut player = current["player"].take();
        for (id, count) in grants {
            grant_reward_item(state, pkg, THEME, detail, &mut player, current, &json!({"id":id,"count":count}), now)?;
        }
        current["player"] = player;
    }
    Ok(())
}

pub(in crate::rlv2) fn chaos_exp_bonus(pkg: &Package, current: &Value) -> i64 {
    let level = current["module"]["chaos"]["level"].as_i64().unwrap_or(0);
    effects(pkg, current, &["chaos_player_exp_up"]).into_iter().map(|(_, buff)| {
        let step = (buff.num("count").unwrap_or(1.0) as i64).max(1);
        (level / step) * (100.0 * buff.num("up").unwrap_or(0.0)).round() as i64
    }).sum()
}

pub(in crate::rlv2) fn victory_effects(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    battle_id: &str,
) -> Result<i64, RuleError> {
    let mut rng = rng_for(current, &format!("victory|{battle_id}"));
    let before = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
    for (slot, buff) in effects(pkg, current, &["layer_after_battle_data", "battle_extra_reward"]) {
        if !rng_chance(&mut rng, buff.num("prob").unwrap_or(1.0)) {
            continue;
        }
        if buff.key == "layer_after_battle_data" {
            let layer = &mut current["inventory"]["relic"][&slot]["layer"];
            let old = layer.as_i64().unwrap_or(0);
            let max = buff.num("max").unwrap_or(i64::MAX as f64) as i64;
            let new = old.saturating_add(buff.num("scale").unwrap_or(1.0) as i64).min(max);
            if new != old {
                *layer = json!(new);
                state.set_value(&["rlv2", "current", "inventory", "relic", &slot, "layer"], json!(new))?;
            }
        } else {
            let count = buff.num("count").unwrap_or(0.0) as i64;
            match buff.text("id").as_deref() {
                Some("rogue_3_hp") => {
                    add_hp(player, "current", count);
                    clamp_hp_current(player);
                }
                Some("rogue_3_gold") => {
                    add_property_i64(player, "gold", count);
                    run_counter_add(state, &["samiGold"], count.max(0));
                }
                Some("rogue_3_population") => {
                    let max = &mut player["property"]["population"]["max"];
                    *max = json!(max.as_i64().unwrap_or(0).saturating_add(count));
                }
                _ => {}
            }
        }
    }
    Ok(player["property"]["hp"]["current"].as_i64().unwrap_or(before) - before)
}

pub(in crate::rlv2) fn battle_boxes(
    detail: &Record<'_>, current: &Value, stage: &str, battle_id: &str,
) -> Value {
    let Some(constants) = detail.table("GameConst") else { return json!({}) };
    let probs = scrap::row(detail, "Stages", stage).and_then(|row| row.list("BoxProb"));
    let mut rng = rng_for(current, &format!("boxes|{battle_id}"));
    let mut boxes = Map::new();
    for (index, field) in ["NormBoxTrapId", "RareBoxTrapId", "BadBoxTrapId"].iter().enumerate() {
        let Some(id) = constants.str(field) else { continue };
        if probs.as_ref().and_then(|values| values.f32(index))
            .is_some_and(|rate| rng_chance(&mut rng, f64::from(rate)))
        {
            boxes.insert(id.into(), json!(1));
        }
    }
    if boxes.is_empty() && sami_modes::investigation(current) == Some(3) {
        if let Some(id) = constants.str("NormBoxTrapId") {
            boxes.insert(id.into(), json!(1));
        }
    }
    Value::Object(boxes)
}

pub(in crate::rlv2) fn box_gold(pkg: &Package, current: &Value, report: &Value) -> i64 {
    let Some(consts) = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .and_then(|detail| detail.table("GameConst"))
    else {
        return 0;
    };
    let bonuses = effects(pkg, current, &["extra_gold_from_chest"]);
    let events = &report["battleData"]["stats"]["extraBattleInfo"];
    [
        ("NormBoxTrapId", 2),
        ("RareBoxTrapId", 4),
        ("BadBoxTrapId", 10),
    ]
    .into_iter()
    .filter_map(|(field, gold)| {
        let id = consts.str(field)?;
        let key = format!("SIMPLE,{id},{id}");
        let count = events[&key]
            .as_i64()
            .or_else(|| {
                events
                    .as_array()?
                    .iter()
                    .find(|entry| entry["Key"].as_str() == Some(key.as_str()))?["Value"]
                    .as_i64()
            })
            .unwrap_or(0)
            .clamp(0, 99);
        let extra: i64 = bonuses.iter()
            .filter(|(_, buff)| buff.text("id").as_deref() == Some(id))
            .filter_map(|(_, buff)| buff.num("count").map(|count| count as i64))
            .sum();
        Some(count * (gold + extra))
    })
    .sum()
}

pub(in crate::rlv2) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    node_type: i64,
    zone: i64,
    salt: &str,
    now: i64,
) -> Vec<Vec<Value>> {
    let mut rng = rng_for(current, salt);
    let boss = node_type & 4 != 0;
    let elite = node_type & 2 != 0;
    let gold = if boss {
        4
    } else if elite {
        4 + zone.min(6) / 2
    } else {
        2 + zone.min(6) / 2
    };
    let mut groups = Vec::new();
    for (slot, buff) in effects(pkg, current, &["add_totem_drop"]) {
        if rng_chance(&mut rng, buff.num("rate").unwrap_or(0.0)) {
            if let Some(id) = random_totem(current, pkg, &format!("extra|{salt}|{slot}")) {
                groups.push(vec![json!({"id":id,"count":1,"sub":0})]);
            }
        }
    }
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return groups;
    }
    groups.insert(0, vec![json!({"id":"rogue_3_gold","count":gold,"sub":0})]);
    let totem_count = if boss {
        3
    } else if rng.next_f64() < if elite { 0.8 } else { 0.4 } {
        2
    } else {
        0
    };
    let mut totems = Vec::new();
    for n in 0..totem_count {
        if let Some(id) = random_totem(current, pkg, &format!("battle|{salt}|{n}")) {
            totems.push(json!({"id":id,"count":1,"sub":n}));
        }
    }
    if !totems.is_empty() {
        groups.push(totems);
    }
    if rng.next_f64() < 0.25 {
        groups.push(vec![json!({"id":"rogue_3_vision","count":1,"sub":0})]);
    } else if rng.next_f64() < 0.2 {
        groups.push(vec![json!({"id":"rogue_3_hp","count":1,"sub":0})]);
    }
    if boss || elite || rng.next_f64() < 0.35 {
        let pool = relic_pool(state, detail, current, now);
        if let Some(id) = pick(&pool, &mut rng) {
            groups.push(vec![json!({"id":id,"count":1,"sub":0})]);
        }
    }
    groups
}

pub(in crate::rlv2) fn invite_available(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> bool {
    sami_modes::investigation(current).is_none()
        && super::super::sami_story::expansion_open(detail, 2, now)
        && scrap::row(detail, "Enrolls", "rogue_3_enroll_2")
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|release| super::super::sami_progress::has_clear_since(state, release))
        && !has_relic(current, "rogue_3_relic_boss_4a")
}

pub(in crate::rlv2) fn relic_pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> Vec<String> {
    let mut eligible: Vec<_> = super::super::item_pool(detail, THEME, "relic")
        .into_iter()
        .filter(|id| !has_relic(current, id))
        .collect();
    if invite_available(state, detail, current, now) {
        eligible.push("rogue_3_relic_boss_4a".into());
    }
    eligible
}

pub(in crate::rlv2) fn shop_price(current: &Value, base: i64, discounted: i64) -> i64 {
    let percent = if has_paradigm(current, "rogue_3_chaos_5_a") {
        if base >= 16 {
            200
        } else {
            150
        }
    } else if has_paradigm(current, "rogue_3_chaos_5") {
        125
    } else {
        100
    };
    discounted.saturating_mul(percent).saturating_add(99) / 100
}

pub(in crate::rlv2) fn battle_exp(current: &Value, zone: i64, node_type: i64, stage: &str) -> i64 {
    let floor = if (1..=7).contains(&zone) {
        zone
    } else {
        current
            .pointer(&format!("/map/zones/{zone}/id"))
            .and_then(Value::as_str)
            .and_then(|id| id.strip_prefix("zone_s_")?.split('_').next()?.parse().ok())
            .unwrap_or(3)
    };
    if node_type & 4 != 0 {
        44 + (floor - 3).max(0) * 13
    } else if node_type & 2 != 0 {
        [16, 25, 33, 41, 50, 58, 66][floor.clamp(1, 7) as usize - 1]
    } else if stage.starts_with("ro3_ev_") {
        22
    } else {
        [13, 16, 19, 22, 27, 30, 33][floor.clamp(1, 7) as usize - 1]
    }
}
