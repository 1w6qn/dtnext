//! 投影理想域战斗效果；禁出战名单以本场编队与战报的交集结算。
use super::super::*;
use std::collections::BTreeSet;

const BATTLE: &[&str] = &["rlv2", "battle"];
const THEME: &str = "rogue_6";
const TRADER: &str = "enemy_2153_shcan";

pub(in crate::rlv2) fn trader_escaped(report: &Value) -> bool {
    report["battleData"]["stats"]["enemyStats"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|row| {
            let key = &row["Key"];
            key["enemyId"] == TRADER
                && (key["counterType"] == "REACH_EXIT" || key["counterType"] == 2)
                && row["Value"].as_i64().unwrap_or(0) > 0
        })
}

pub(in crate::rlv2) fn settle_shop_loot(player: &mut Value, outcome: &BattleOutcome) {
    if outcome.give_up || outcome.interrupt {
        return;
    }
    if outcome.blackstream_trader_escaped {
        let gold = player["property"]["gold"].as_i64().unwrap_or(0).clamp(0, 99);
        add_property_i64(player, "gold", -gold);
    } else if !outcome.enemy_kills.contains_key(TRADER) {
        return;
    }
    let Some(pending) = player["pending"].as_array_mut() else { return };
    pending.retain_mut(|event| {
        if event["type"] != "BATTLE_SHOP" {
            return true;
        }
        if outcome.blackstream_trader_escaped {
            return false;
        }
        // 战报尚未确认保险柜拾取与货位的对应关系。击倒暂开放首件余货，保留原货位编号。
        let Some(goods) = event["content"]["battleShop"]["goods"].as_array_mut() else {
            return false;
        };
        let mut kept = false;
        for good in goods {
            if good["count"].as_i64().unwrap_or(0) > 0 {
                good["count"] = json!(i64::from(!kept));
                kept = true;
            }
        }
        kept
    });
}

pub(in crate::rlv2) fn close_shop(
    state: &mut PlayerState,
    current: &Value,
    zone: &str,
    node: &str,
    victory: bool,
) -> Result<(), RuleError> {
    // 原店的战利品只保留在待办中。失败保护生效时也不能从上次离店的缓存恢复商品。
    for (key, area) in current["map"]["zones"].as_object().into_iter().flatten() {
        let Some(id) = area["id"].as_str() else { continue };
        for (index, cell) in area["nodes"].as_object().into_iter().flatten() {
            let here = key == zone && index == node;
            if !here && !(victory && matches!(cell["type"].as_i64(), Some(EV_SHOP | EV_BATTLE_SHOP))) {
                continue;
            }
            for branch in ["scrapShops", "scrapSoldAtShop", "storeroomShops"] {
                crate::ext::ext_remove(state, &["rlv2", "run", branch, key, index])?;
            }
            let path = ["rlv2", "current", "module", "gridZone", "zones", id, "nodes", index, "content", "shop"];
            state.remove_value_with_delta(&path)?;
            if here {
                state.set_value(
                    &["rlv2", "current", "map", "zones", key, "nodes", index, "type"],
                    json!(super::super::event_kind::EMPTY_GLADE),
                )?;
                state.remove_value_with_delta(&["rlv2", "current", "map", "zones", key, "nodes", index, "stage"])?;
                state.remove_value_with_delta(&["rlv2", "current", "module", "gridZone", "zones", id, "nodes", index, "content", "kind"])?;
                state.set_value(&["rlv2", "current", "module", "gridZone", "zones", id, "nodes", index, "state"], json!(2))?;
            }
        }
    }
    Ok(())
}

fn attr_rune(key: &str, values: &[(&str, f64)]) -> Value {
    let blackboard: Vec<_> = values
        .iter()
        .map(|(key, value)| json!({"key":key,"value":value,"valueStr":null}))
        .collect();
    json!({"key":key,"blackboard":blackboard})
}

fn prefab_rune(key: &str, prefab: &str, values: &[(&str, f64)]) -> Value {
    let mut rune = attr_rune(key, values);
    rune["blackboard"]
        .as_array_mut()
        .expect("rune blackboard")
        .insert(0, json!({"key":"key","value":0,"valueStr":prefab}));
    rune
}

fn battle_runes(main: Option<&str>, utopia: Option<&str>) -> Vec<Value> {
    let enemy = "enemy_attribute_mul";
    let ally = "char_attribute_mul";
    let mut runes = Vec::new();
    match utopia {
        Some("variation_7") => runes.push(prefab_rune(
            "global_buff_normal",
            "rogue_6_wooden_weather_7",
            &[
                ("value", 1.0),
                ("atk", 0.004),
                ("max_hp", 0.01),
                ("atk_max", 0.4),
                ("max_hp_max", 1.0),
            ],
        )),
        Some("variation_1") => {
            runes.push(attr_rune(ally, &[("atk", 0.5)]));
            runes.push(prefab_rune(
                "char_ability_new",
                "rogue_6_wooden_weather_1",
                &[("damage_scale", 0.2)],
            ));
        }
        Some("variation_2") => {
            runes.push(attr_rune("char_skill_cost_mul", &[("scale", 0.6)]));
            runes.push(prefab_rune(
                "global_buff_normal",
                "rogue_6_wooden_weather_2",
                &[("cooldown", 3.0)],
            ));
        }
        Some("variation_3") => runes.push(prefab_rune(
            "global_buff_normal",
            "rogue_6_wooden_weather_3",
            &[("ally_damage", 0.03), ("enemy_damage", 0.005)],
        )),
        Some("variation_4") => runes.push(prefab_rune(
            "char_ability_new",
            "rogue_6_wooden_weather_4",
            &[
                ("rogue_6_wooden_weather_4[real].attack_speed", 30.0),
                ("rogue_6_wooden_weather_4[down].attack_speed", -50.0),
            ],
        )),
        _ => {}
    }
    let Some((family, suffix)) = main.and_then(|id| id.rsplit_once('_')) else {
        return runes;
    };
    let index = match suffix {
        "a" => 0,
        "b" => 1,
        "c" => 2,
        _ => return runes,
    };
    match family {
        "rogue_6_weather_1" => {
            let mult = [0.1, 0.2, 0.3][index];
            runes.push(attr_rune(enemy, &[("atk", mult), ("max_hp", mult)]));
            // 关卡资产确认这些组都是猎犬 proto；少数关卡只有一到两组。
            for group in &["shsdgo", "shsdgo2", "shsdgo3", "shsdgo4"][..[1, 2, 4][index]] {
                runes.push(prefab_rune("level_hidden_group_enable", group, &[]));
            }
        }
        "rogue_6_weather_2" => {
            runes.push(attr_rune(enemy, &[("move_speed", -0.15)]));
            runes.push(prefab_rune(
                "misc_add_env_system",
                "env_047_rogue6_storm",
                &[("atk", [-0.2, -0.35, -0.5][index])],
            ));
        }
        "rogue_6_weather_3" => {
            runes.push(prefab_rune(
                "char_ability_new",
                "rogue_6_frozen[limited][once]",
                &[("freeze", [5.0, 10.0, 15.0][index])],
            ));
            runes.push(prefab_rune(
                "global_buff_normal",
                "rogue_6_weather_3",
                &[
                    ("interval", [60.0, 45.0, 30.0][index]),
                    ("cold_duration", 15.0),
                ],
            ));
        }
        "rogue_6_weather_4" => runes.push(prefab_rune(
            "global_buff_normal",
            "damage_scale[in][phy]",
            &[("damage_scale", [1.25, 1.4, 1.7][index])],
        )),
        "rogue_6_weather_6" => runes.push(prefab_rune(
            "global_buff_normal",
            "rogue_6_char_loss_hp[max]",
            &[("hp_ratio", [0.3, 0.5, 0.7][index])],
        )),
        "rogue_6_weather_7" => runes.push(attr_rune(
            "level_cost_increase_time_mul",
            &[("scale", 1.0 / [0.8, 0.75, 0.6][index])],
        )),
        "rogue_6_weather_8" => runes.push(attr_rune(
            ally,
            &[
                ("atk", [0.1, 0.15, 0.2][index]),
                ("max_hp", [0.1, 0.2, 0.3][index]),
            ],
        )),
        // 资产名的 Balck 拼写是原名，不是迷彩；只锁定模型色。
        "rogue_6_weather_10" => runes.push(prefab_rune(
            "char_ability_new",
            "rogue_3_SetSpineColorBalck",
            &[],
        )),
        _ => {}
    }
    runes
}

fn disable_marker(pkg: &Package) -> Option<&str> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?
        .table("GridZone")?
        .table("ModuleConsts")?
        .str("SecretZoneDisableBuff")
        .filter(|id| !id.is_empty())
}

fn squad_instances(squad: &Value) -> BTreeSet<String> {
    squad["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|slot| slot["charInstId"].as_i64().filter(|id| *id > 0))
        .map(|id| id.to_string())
        .collect()
}

pub(in crate::rlv2) fn prepare(
    state: &mut PlayerState,
    pkg: &Package,
    squad: &Value,
) -> Result<(), RuleError> {
    let mut snapshot = crate::ext::ext_get(state, BATTLE)
        .ok_or_else(|| RuleError::internal("理想域缺少开战状态"))?;
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::internal("对局状态缺失"))?;
    if let Some(away) = current["troop"]["expedition"].as_array() {
        let selected = squad_instances(squad);
        if away.iter().filter_map(Value::as_str).any(|id| selected.contains(id)) {
            return Err(RuleError::bad_request("先行探索中的干员不能出战"));
        }
    }
    snapshot["relicSquad"] = json!(squad_instances(squad));
    let before = current["inventory"]["relic"].clone();
    super::super::blackstream_relics::triggers::dynamic_layers(state, pkg, &mut current);
    if current["inventory"]["relic"] != before {
        state.set_value(&["rlv2", "current", "inventory", "relic"], current["inventory"]["relic"].clone())?;
    }
    let zone = snapshot["zone"].as_i64().unwrap_or(0);
    let node = snapshot["node"].as_str().unwrap_or_default();
    let utopia = portal::utopia_variation(&current, zone);
    let weather = super::super::blackstream_mechanics::active_weather(&current, zone);
    let hunt = snapshot["hunt"].as_bool() == Some(true);
    let main = if hunt { None } else { weather.main_at(node) };
    let mut runes = battle_runes(main, utopia);
    runes.extend(super::super::blackstream_relics::triggers::floor_entry_runes(state, pkg));
    let stage = snapshot["stage"].as_str().unwrap_or_default();
    let island = !hunt && super::super::blackstream_story::is_island(state, &zone.to_string(), node);
    runes.extend(super::super::blackstream_story::battle_runes(state, pkg, &current, stage, island));
    runes.extend(super::super::blackstream_difficulty::battle_runes(state, pkg, &current, zone));
    runes.extend(super::super::blackstream_bands::battle_runes(pkg, &current));
    runes.extend(super::super::development::battle_runes(state, pkg));
    for id in ["rogue_6_band_6", "rogue_6_band_7"] {
        if super::super::blackstream_mechanics::has_relic(&current, id) {
            if let Some(buffs) = relic_buffs(pkg, THEME, id) {
                for buff in buffs.iter().filter(|buff| buff.key == "char_attribute_mul") {
                    let attributes: Vec<_> = ["atk", "def", "max_hp"].into_iter()
                        .filter_map(|key| Some((key, buff.num(key)?))).collect();
                    runes.push(attr_rune(&buff.key, &attributes));
                }
            }
            break;
        }
    }
    if !runes.is_empty() {
        let mut player = current["player"].clone();
        let buffs = player
            .pointer_mut("/pending/0/content/battle/unKeepBuff")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| RuleError::internal("理想域战斗效果投影缺失"))?;
        buffs.append(&mut runes);
        state.set_value(&["rlv2", "current", "player"], player)?;
    }
    if main.is_some() && weather.fertile_at(node) {
        snapshot["fertileHope"] = json!(true);
    }
    if utopia == Some("variation_8")
        && snapshot["stage"]
            .as_str()
            .is_some_and(|id| id.starts_with("ro6_duel_"))
    {
        let marker =
            disable_marker(pkg).ok_or_else(|| RuleError::internal("缺少乌托邦禁出战标识"))?;
        let mut selected = Vec::new();
        let chars = &current["troop"]["chars"];
        for inst in squad_instances(squad) {
            let Some(ch) = chars.get(&inst) else { continue };
            if ch["charBuff"]
                .as_array()
                .is_some_and(|buffs| buffs.iter().any(|id| id.as_str() == Some(marker)))
            {
                return Err(RuleError::bad_request("该干员已在消耗螺旋出战过"));
            }
            selected.push(inst);
        }
        snapshot["duelSquad"] = json!(selected);
        crate::ext::ext_set(state, &["rlv2", "run", "duelDisableMarker"], json!(marker))?;
    }
    crate::ext::ext_set(state, BATTLE, snapshot)?;
    Ok(())
}

pub(in crate::rlv2) fn lock_deployed(
    state: &mut PlayerState,
    pkg: &Package,
    snapshot: &Value,
    deployed: &BTreeSet<String>,
) -> Result<(), RuleError> {
    let Some(squad) = snapshot["duelSquad"].as_array() else {
        return Ok(());
    };
    let marker = disable_marker(pkg).ok_or_else(|| RuleError::internal("缺少乌托邦禁出战标识"))?;
    for inst in squad.iter().filter_map(Value::as_str) {
        let Some(ch) = state.get(&["rlv2", "current", "troop", "chars", inst]) else {
            continue;
        };
        if !ch["charId"]
            .as_str()
            .is_some_and(|id| deployed.contains(id))
        {
            continue;
        }
        let mut buffs = ch["charBuff"].as_array().cloned().unwrap_or_default();
        if !buffs.iter().any(|id| id.as_str() == Some(marker)) {
            buffs.push(json!(marker));
            state.set_value(
                &["rlv2", "current", "troop", "chars", inst, "charBuff"],
                json!(buffs),
            )?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn clear_duel_locks(
    state: &mut PlayerState,
    current: &mut Value,
) -> Result<(), RuleError> {
    let path = ["rlv2", "run", "duelDisableMarker"];
    let Some(marker) = state.get_str(&[crate::ext::EXT, "rlv2", "run", "duelDisableMarker"]) else {
        return Ok(());
    };
    if let Some(chars) = current
        .pointer_mut("/troop/chars")
        .and_then(Value::as_object_mut)
    {
        for (inst, ch) in chars {
            if let Some(buffs) = ch["charBuff"].as_array_mut() {
                let before = buffs.len();
                buffs.retain(|id| id.as_str() != Some(marker.as_str()));
                if buffs.len() != before {
                    state.set_value(
                        &["rlv2", "current", "troop", "chars", inst, "charBuff"],
                        json!(buffs),
                    )?;
                }
            }
        }
    }
    crate::ext::ext_remove(state, &path)?;
    Ok(())
}
