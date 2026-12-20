use super::super::*;
use std::collections::BTreeSet;

const THEME: &str = "rogue_5";

pub(in crate::rlv2) fn random_item_multipliers(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    relic_id: &str,
    now: i64,
) -> Vec<(String, i64, i64)> {
    let property = &player["property"];
    let slots = current["inventory"]["relic"].as_object().map_or(0, serde_json::Map::len);
    let mut rng = SeededRng::new(seed(now, THEME, &format!("item-multiplier|{relic_id}|{slots}")));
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
                    let value = match roguelike_item_type(pkg, detail, id).as_deref() {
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
pub(in crate::rlv2) const CANDLE: &str = "rogue_5_candle_1";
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
pub(in crate::rlv2) const RECALL_STAGE: &str = "ro5_b_8";
const GUIDED: i64 = 4;
const NON_GUIDED: i64 = 5;
const CAMP: i64 = 524_288;
const DUEL: i64 = 262_144;

pub(in crate::rlv2) fn record_ending(state: &mut PlayerState, brief: &Value) -> Result<(), RuleError> {
    if let Some(ending) = brief["ending"].as_str().filter(|id| !id.is_empty()) {
        crate::ext::ext_set_i64(state, &["rlv2", "jiyuanEndings", ending], 1)?;
        crate::ext::ext_set_i64(state, &["rlv2", "jiyuanEndings", "any"], 1)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn ended(state: &mut PlayerState, ending: &str) -> bool {
    if crate::ext::ext_get_i64(state, &["rlv2", "jiyuanEndings", ending]) == Some(1) {
        return true;
    }
    // 导入档可能已有官服结局记录，但没有服务端的训练快照。
    let rows = state.get(&["rlv2", "outer", THEME, "record", "history"]);
    rows.as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|row| {
            let entry = row.get("brief").unwrap_or(row);
            let mode = entry.get("mode").or_else(|| row.get("mode"));
            let cleared = match entry.get("result") {
                Some(result) => mode.and_then(Value::as_str) == Some("NORMAL")
                    && result.as_i64() == Some(1),
                None => mode.is_none_or(|value| value == "NORMAL")
                    && entry["success"].as_i64() == Some(1),
            };
            cleared && entry["ending"].as_str().is_some_and(|id| {
                id.starts_with("ro5_ending_") && (ending == "any" || ending == id)
            })
        })
}

pub(in crate::rlv2) fn candled(char: &Value) -> bool {
    char["charBuff"]
        .as_array()
        .is_some_and(|buffs| buffs.iter().any(|buff| buff.as_str() == Some(CANDLE)))
}

fn stash_available(current: &Value) -> bool {
    current
        .pointer("/inventory/stashRecruit")
        .and_then(Value::as_array)
        .is_some_and(|stash| !stash.is_empty())
}

pub(in crate::rlv2) fn show_choice(state: &mut PlayerState, current: &Value, choice: &str) -> bool {
    match choice {
        "choice_ro5_market_31" | "choice_ro5_market_32" => {
            !has_relic(current, INSTRUMENT) && ended(state, "any")
        }
        "choice_ro5_market_30" | "choice_ro5_market_37" => {
            has_relic(current, DOLL) && !has_relic(current, UNFORGIVEN)
        }
        "choice_ro5_camp1_6" | "choice_ro5_camp2_6" | "choice_ro5_camp1_7"
        | "choice_ro5_camp2_7" => has_relic(current, DOLL) && !has_relic(current, UNCEASING),
        "choice_ro5_end4_5" => has_relic(current, STELE),
        "choice_ro5_end4_6" => has_relic(current, SCROLL),
        "choice_ro5_end4_7" => has_relic(current, PAINT),
        "choice_ro5_end4_8" | "choice_ro5_end4_10" => has_relic(current, UNFORGIVEN) && has_relic(current, UNCEASING),
        _ if recall_choice(choice) => has_relic(current, INSTRUMENT) && !has_relic(current, DOLL),
        "choice_ro5_camp1_3" | "choice_ro5_camp2_3" => {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "jiyuanBorrowed"]).is_none()
                && current
                    .pointer("/troop/chars")
                    .and_then(Value::as_object)
                    .is_some_and(|chars| chars.values().any(|ch| !candled(ch)))
        }
        "choice_ro5_camp1_2" | "choice_ro5_camp2_2" => learned(state, "rogue_5_outbuff_9"),
        "choice_ro5_scout_1" | "choice_ro5_scout_3" => learned(state, "rogue_5_outbuff_7"),
        "choice_ro5_end1_1" | "choice_ro5_end1_2" => !has_relic(current, SCROLL),
        "choice_ro5_end1_3" | "choice_ro5_end1_4" => has_relic(current, SCROLL),
        "choice_ro5_scout_4" => has_relic(current, BOX) && !has_relic(current, PAINT) && !has_relic(current, SCROLL),
        "choice_ro5_scout_5" => has_relic(current, BOX) && has_relic(current, SCROLL),
        _ => true,
    }
}

pub(in crate::rlv2) fn borrow_candle(state: &mut PlayerState) -> Result<(), RuleError> {
    let key = ["rlv2", "run", "jiyuanBorrowed"];
    if crate::ext::ext_get_i64(state, &key).is_some() {
        return Err(RuleError::bad_request("本次探索已借用司岁台库存"));
    }
    crate::ext::ext_set_i64(state, &key, 1).map(drop)
}

pub(in crate::rlv2) fn choice_condition(current: &Value, player: &Value, choice: &str) -> Option<bool> {
    if let Some((kind, cost)) = expedition_spec(choice) {
        return Some(
            (kind != "GUIDED" || (has_relic(current, BOX) && !has_relic(current, PAINT)))
                && (cost == 0 || player["property"]["hp"]["current"].as_i64().unwrap_or(0) > cost)
                && current["troop"]["chars"].as_object().is_some_and(|chars| {
                    chars.keys().any(|inst| can_dispatch(current, inst, kind))
                }),
        );
    }
    Some(match choice {
        "choice_ro5_market_32" => true,
        "choice_ro5_end4_5" => has_relic(current, STELE),
        "choice_ro5_end4_6" => has_relic(current, SCROLL),
        "choice_ro5_end4_7" => has_relic(current, PAINT),
        "choice_ro5_end4_8" | "choice_ro5_end4_10" => has_relic(current, UNFORGIVEN) && has_relic(current, UNCEASING),
        _ if recall_choice(choice) => has_relic(current, INSTRUMENT) && !has_relic(current, DOLL),
        "choice_ro5_end1_1" => has_relic(current, STELE) && !has_relic(current, SCROLL),
        "choice_ro5_end1_2" => !has_relic(current, SCROLL),
        "choice_ro5_end1_3" => has_relic(current, STELE) && has_relic(current, SCROLL),
        "choice_ro5_end1_4" => has_relic(current, SCROLL),
        "choice_ro5_camp1_1"
        | "choice_ro5_camp2_1"
        | "choice_ro5_portal2_2"
        | "choice_ro5_portal3_2"
        | "choice_ro5_portal4_2"
        | "choice_ro5_portal5_2"
        | "choice_ro5_portal6_2"
        | "choice_ro5_portalboss_2" => stash_available(current),
        "choice_ro5_camp1_5" | "choice_ro5_camp2_5" => {
            has_relic(current, BOARD) && !has_relic(current, SCROLL) && !has_relic(current, PAINT)
        }
        "choice_ro5_end2_1" => current
            .pointer("/troop/chars")
            .and_then(Value::as_object)
            .is_some_and(|chars| chars.values().any(candled)),
        "choice_ro5_scout_6" => {
            !has_relic(current, SCROLL)
                && current
                    .pointer("/troop/expeditionDetails")
                    .and_then(Value::as_object)
                    .is_some_and(|rows| rows.values().any(|v| v.as_i64() == Some(GUIDED)))
        }
        "choice_ro5_bosslokk_1" => current
            .pointer("/troop/chars")
            .and_then(Value::as_object)
            .is_some_and(|chars| chars.values().filter(|ch| candled(ch)).count() >= 5),
        "choice_ro5_bosslokk_3" => {
            player
                .pointer("/property/hp/max")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                >= 15
        }
        "choice_ro5_bosslokk_4" => {
            player
                .pointer("/property/hp/current")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 3
        }
        _ => return None,
    })
}

pub(in crate::rlv2) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let (stem, opts): (&str, &[u8]) = match scene {
        "scene_ro5_gild8_enter" => ("gild8", &[1, 6, 7, 8, 9, 10, 11, 2, 3]),
        "scene_ro5_gild8_1" | "scene_ro5_gild8_2" | "scene_ro5_gild8_4" => ("gild8", &[5]),
        id if id.starts_with("scene_ro5_gild") => {
            let (stem, step) = id.strip_prefix("scene_ro5_")?.rsplit_once('_')?;
            if !matches!(stem.strip_prefix("gild")?.parse::<u8>().ok()?, 1..=7) {
                return None;
            }
            let choices: &[u8] = match step {
                "enter" => &[1, 2, 3, 4],
                "2" => &[5, 6, 7, 8],
                "3" => &[9, 10, 11, 8],
                "1" | "4" | "5" => return Some(vec!["choice_leave".into()]),
                _ => return None,
            };
            (stem, choices)
        }
        "scene_ro5_end1_enter" => ("end1", &[1, 2, 3, 4]),
        "scene_ro5_end2_enter" => ("end2", &[1]),
        "scene_ro5_end2_1" => ("end2", &[2]),
        "scene_ro5_end3_enter" => ("end3", &[1]),
        "scene_ro5_end4_enter" => ("end4", &[1, 2, 8]),
        "scene_ro5_end4_1" => ("end4", &[4, 5, 6, 7, 10]),
        "scene_ro5_end4_2" => ("end4", &[3]),
        "scene_ro5_end4_3" => ("end4", &[9]),
        "scene_ro5_market_enter" => ("market", &[1, 2, 3, 4, 5, 6, 7, 30, 31, 36, 39, 43]),
        "scene_ro5_market_19" => ("market", &[32, 34]),
        "scene_ro5_market_20" => ("market", &[33]),
        "scene_ro5_market_23" => ("market", &[37, 38]),
        "scene_ro5_market_24" => ("market", &[33]),
        "scene_ro5_bosslokk_enter" => ("bosslokk", &[1, 3, 4, 5]),
        "scene_ro5_bosslokk_1" => ("bosslokk", &[2]),
        "scene_ro5_bosslokk_2" | "scene_ro5_bosslokk_3" => {
            return Some(vec!["choice_leave".into()]);
        }
        "scene_ro5_heaven3_enter" => {
            return Some(vec!["choice_ro5_heaven3_1".into(), "choice_leave".into()]);
        }
        "scene_ro5_heaven3_1"
        | "scene_ro5_camp1_1"
        | "scene_ro5_camp2_1"
        | "scene_ro5_camp1_3"
        | "scene_ro5_camp2_3"
        | "scene_ro5_end1_1"
        | "scene_ro5_end1_2"
        | "scene_ro5_end3_1" => return Some(vec!["choice_leave".into()]),
        "scene_ro5_scout_enter" => ("scout", &[1, 2, 3, 4, 5]),
        "scene_ro5_chest_enter" => ("chest", &[1, 2]),
        "scene_ro5_chest_1" => return Some(vec!["choice_leave".into()]),
        "scene_ro5_scout_4" => ("scout", &[6]),
        "scene_ro5_scout_1" | "scene_ro5_scout_2" | "scene_ro5_scout_3" | "scene_ro5_scout_5"
        | "scene_ro5_scout_6" => return Some(vec!["choice_leave".into()]),
        "scene_ro5_camp1_enter" => ("camp1", &[1, 2, 3, 4, 5, 6]),
        "scene_ro5_camp2_enter" => ("camp2", &[1, 2, 3, 4, 5, 6]),
        "scene_ro5_camp1_2" => ("camp1", &[7, 8]),
        "scene_ro5_camp2_2" => ("camp2", &[7, 8]),
        "scene_ro5_sala1_enter" => ("sala1", &[1, 3, 4]),
        "scene_ro5_sala2_enter" => ("sala2", &[1, 3, 4]),
        "scene_ro5_sala1_1" => ("sala1", &[2]),
        "scene_ro5_sala2_1" => ("sala2", &[2]),
        "scene_ro5_sala1_3" => ("sala1", &[5]),
        "scene_ro5_sala2_3" => ("sala2", &[5]),
        "scene_ro5_portal1_enter" => ("portal1", &[1, 3, 5]),
        "scene_ro5_portal1_1" => ("portal1", &[2]),
        "scene_ro5_portal1_2" => ("portal1", &[4]),
        "scene_ro5_portal1_3" => ("portal1", &[6]),
        "scene_ro5_portal2_enter" => ("portal2", &[1, 2, 5, 7]),
        "scene_ro5_portal2_1" => ("portal2", &[3]),
        "scene_ro5_portal2_2" => ("portal2", &[4]),
        "scene_ro5_portal2_3" => ("portal2", &[6]),
        "scene_ro5_portal2_4" => ("portal2", &[8]),
        "scene_ro5_portal3_enter" => ("portal3", &[1, 2, 5, 7]),
        "scene_ro5_portal3_1" => ("portal3", &[3]),
        "scene_ro5_portal3_2" => ("portal3", &[4]),
        "scene_ro5_portal3_3" => ("portal3", &[6]),
        "scene_ro5_portal3_4" => ("portal3", &[8]),
        "scene_ro5_portalcopper_enter" => ("portalcopper", &[1, 2, 5, 7]),
        "scene_ro5_portalcopper_1" => ("portalcopper", &[3]),
        "scene_ro5_portalcopper_2" => ("portalcopper", &[4]),
        "scene_ro5_portalcopper_3" => ("portalcopper", &[6]),
        "scene_ro5_portalcopper_4" => ("portalcopper", &[8]),
        "scene_ro5_portalboss_enter" => ("portalboss", &[1, 2, 5]),
        "scene_ro5_portalboss_1" => ("portalboss", &[3]),
        "scene_ro5_portalboss_2" => ("portalboss", &[4]),
        "scene_ro5_portalboss_3" => ("portalboss", &[6]),
        _ => return None,
    };
    Some(
        opts.iter()
            .map(|n| format!("choice_ro5_{stem}_{n}"))
            .collect(),
    )
}

pub(in crate::rlv2) fn scene(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    node: &str,
    kind: i64,
) -> Option<&'static str> {
    let key = zone.to_string();
    let sky = current.pointer(&format!("/module/sky/zones/{key}"));
    let sky_kind = super::super::portal::sky_node_kind(current, zone, node);
    match (zone, kind, sky_kind) {
        (5, EV_STORY, _) => Some("scene_ro5_end1_enter"),
        (6, EV_STORY, _) => Some("scene_ro5_end2_enter"),
        (7, EV_STORY, _) => Some("scene_ro5_end3_enter"),
        (8, EV_STORY, _) => Some("scene_ro5_end4_enter"),
        (1, EV_PORTAL, _) => Some("scene_ro5_portal1_enter"),
        (4, EV_PORTAL, _) if has_relic(current, BOX) => Some("scene_ro5_portalcopper_enter"),
        (4, EV_PORTAL, _) => Some("scene_ro5_portal3_enter"),
        (7, EV_PORTAL, _) => Some("scene_ro5_portalboss_enter"),
        (3, DUEL, _) => Some("scene_ro5_sala1_enter"),
        (_, DUEL, _) => Some("scene_ro5_sala2_enter"),
        (2, CAMP, _) if node.ends_with('0') => Some("scene_ro5_camp1_enter"),
        (_, CAMP, _) => Some("scene_ro5_camp2_enter"),
        (_, EV_EXPEDITION, _) => Some("scene_ro5_scout_enter"),
        (_, EV_WISH, _) => Some("scene_ro5_chest_enter"),
        (_, _, Some("TRIAL_GATE"))
            if sky.and_then(|data| data["id"].as_str()) == Some("zone_sky_1")
                && super::super::portal::is_sky_ending_gate(state, zone, node)
                && !has_relic(current, BOARD)
                && ended(state, "ro5_ending_2") =>
        {
            Some("scene_ro5_bosslokk_enter")
        }
        (_, _, Some("INCIDENT_BOSS_ONLY"))
            if !has_relic(current, INK) && !has_relic(current, STELE) && ended(state, "ro5_ending_1") =>
        {
            Some("scene_ro5_heaven3_enter")
        }
        _ => None,
    }
}

pub(in crate::rlv2) fn next_floor(current: &Value, zone: i64) -> i64 {
    if zone == 5 && has_relic(current, SCROLL) {
        7
    } else if ((zone == 5 && !has_relic(current, PAINT)) || matches!(zone, 6 | 7)) && has_relic(current, DOLL) {
        8
    } else {
        zone + 1
    }
}

pub(in crate::rlv2) fn continues(current: &Value, zone: i64) -> bool {
    (zone == 5 && (has_relic(current, PAINT) || has_relic(current, SCROLL)))
        || (matches!(zone, 5..=7) && has_relic(current, DOLL))
}

pub(in crate::rlv2) fn floor_options(state: &mut PlayerState) -> crate::rlv2::map::Rogue5FloorOptions {
    let current = state.get(&["rlv2", "current"]).unwrap_or_default();
    let long_box = has_relic(&current, BOX);
    crate::rlv2::map::Rogue5FloorOptions {
        winding_paths: learned(state, "rogue_5_outbuff_49"),
        merchant_paths: has_relic(&current, "rogue_5_band_26"),
        expanded: learned(state, "rogue_5_outbuff_50"),
        long_box,
        expedition: long_box || learned(state, "rogue_5_outbuff_7"),
        duel: learned(state, "rogue_5_outbuff_8"),
    }
}

pub(in crate::rlv2) fn on_enter(
    state: &mut PlayerState,
    current: &mut Value,
    zone: i64,
    node_type: i64,
) -> Result<(), RuleError> {
    if node_type == EV_REST && !super::super::portal::is_sky_zone(current, zone)
        && learned(state, "rogue_5_outbuff_51")
    {
        const KIT: &str = "rogue_5_divinationkit";
        consumable_add(current, KIT, 2);
        state.set_value(
            &["rlv2", "current", "inventory", "consumable", KIT],
            current["inventory"]["consumable"][KIT].clone(),
        )?;
    }
    Ok(())
}

pub(in crate::rlv2) fn prepare_floor(current: &Value, map: &mut Value, zone: i64) {
    if zone == 5 && has_relic(current, SCROLL) {
        replace_boss(map, zone, "ro5_b_4_b");
    }
}

pub(in crate::rlv2) fn replace_boss(map: &mut Value, zone: i64, stage: &str) -> bool {
    let Some(nodes) = map["zones"][zone.to_string()]["nodes"].as_object_mut() else {
        return false;
    };
    let Some(node) = nodes.values_mut().find(|node| {
        node["zone_end"].as_bool() == Some(true) && node["type"].as_i64() == Some(4)
    }) else {
        return false;
    };
    node["stage"] = json!(stage);
    true
}

fn learned(state: &mut PlayerState, skill: &str) -> bool {
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    buff_unlocked(unlocked.as_ref(), skill)
}

pub(in crate::rlv2) fn choice_battle(choice: &str) -> bool {
    matches!(
        choice,
        "choice_ro5_camp1_2"
            | "choice_ro5_camp2_2"
            | "choice_ro5_camp1_5"
            | "choice_ro5_camp2_5"
            | "choice_ro5_sala1_2"
            | "choice_ro5_sala2_2"
            | "choice_ro5_sala1_5"
            | "choice_ro5_sala2_5"
    ) || recall_battle(choice)
}

fn recall_battle(choice: &str) -> bool {
    matches!(choice, "choice_ro5_portal1_6" | "choice_ro5_portal2_8" | "choice_ro5_portal3_8"
        | "choice_ro5_portal4_8" | "choice_ro5_portal5_8" | "choice_ro5_portalboss_6" | "choice_ro5_portalcopper_8")
}

fn recall_choice(choice: &str) -> bool {
    recall_battle(choice) || matches!(choice, "choice_ro5_portal1_5" | "choice_ro5_portal2_7"
        | "choice_ro5_portal3_7" | "choice_ro5_portal4_7" | "choice_ro5_portal5_7"
        | "choice_ro5_portalboss_5" | "choice_ro5_portalcopper_7")
}

pub(in crate::rlv2) fn ending_boss_choice(
    pkg: &Package,
    choice: &str,
    feature: &str,
) -> Result<Option<(i64, String)>, RuleError> {
    let selected = match choice {
        "choice_ro5_end1_1" => (5, "ro5_b_5".into()),
        "choice_ro5_end1_3" => (5, "ro5_b_5_b".into()),
        "choice_ro5_end4_2" => (8, "ro5_b_10".into()),
        "choice_ro5_end4_4" | "choice_ro5_end4_5" | "choice_ro5_end4_6" | "choice_ro5_end4_7"
        | "choice_ro5_end4_8" | "choice_ro5_end4_10" => {
            let stage = relic_buffs(pkg, THEME, feature)
                .into_iter()
                .flatten()
                .find(|buff| buff.key == "change_stage" && buff.text("from").as_deref() == Some("ro5_b_10"))
                .and_then(|buff| buff.text("to"))
                .ok_or_else(|| RuleError::internal("来去处支线缺少关卡替换规则"))?;
            (8, stage)
        }
        _ => return Ok(None),
    };
    Ok(Some(selected))
}

pub(in crate::rlv2) fn change_ending(player: &mut Value, ending: &str) {
    if player["toEnding"].as_str() != Some(ending) {
        player["toEnding"] = json!(ending);
        player["chgEnding"] = json!(true);
    }
}

pub(in crate::rlv2) fn on_story_relic(current: &Value, player: &mut Value, id: &str) {
    match id {
        INSTRUMENT => {
            player["property"]["gold"] = json!(0);
            let max = player["property"]["population"]["max"].as_i64().unwrap_or(0);
            player["property"]["population"]["cost"] = json!(max);
        }
        DOLL => change_ending(player, "ro5_ending_5"),
        PAINT if !has_relic(current, DOLL) => change_ending(player, "ro5_ending_3"),
        SCROLL if !has_relic(current, DOLL) => change_ending(player, "ro5_ending_4"),
        _ => {}
    }
}

pub(in crate::rlv2) fn ending_runes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
) -> Vec<RelicBuff> {
    if !has_relic(current, UNCEASING) || super::super::portal::is_sky_zone(current, zone) {
        return Vec::new();
    }
    let features = crate::ext::ext_get(state, UNCEASING_FEATURES).unwrap_or(Value::Null);
    features.as_array().into_iter().flatten().filter_map(Value::as_str)
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .collect()
}

pub(in crate::rlv2) fn story_choice_rewards(choice: &str) -> Option<Vec<(String, i64)>> {
    Some(match choice {
        "choice_ro5_camp1_6" | "choice_ro5_camp2_6" | "choice_ro5_market_30" => Vec::new(),
        "choice_ro5_camp1_7" | "choice_ro5_camp2_7" => {
            vec![(UNCEASING.into(), 1), ("rogue_5_divinationkit".into(), 9)]
        }
        _ => return None,
    })
}

pub(in crate::rlv2) fn choice_stage(
    pkg: &Package,
    choice: &str,
    current: &Value,
    now: i64,
    event: &str,
) -> Result<Option<String>, RuleError> {
    match choice {
        _ if recall_battle(choice) => Ok(Some(RECALL_STAGE.into())),
        "choice_ro5_camp1_5" | "choice_ro5_camp2_5" => Ok(Some("ro5_dv_5".into())),
        "choice_ro5_sala1_2" => Ok(Some("ro5_duel_1".into())),
        "choice_ro5_sala2_2" => Ok(Some("ro5_duel_2".into())),
        "choice_ro5_sala1_5" => Ok(Some("ro5_duel_3".into())),
        "choice_ro5_sala2_5" => Ok(Some("ro5_duel_4".into())),
        "choice_ro5_camp1_2" | "choice_ro5_camp2_2" => {
            let id_list = pkg
                .record(RLV2_TABLE, RLV2_MODULES, THEME)
                .and_then(|row| row.table("Candle"))
                .and_then(|row| row.list("CandleBattleStageIdList"))
                .ok_or_else(|| RuleError::internal("明烛试炼关卡配置缺失"))?;
            let double = current
                .pointer("/player/cursor/zone")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                >= 4;
            let stages: Vec<_> = dtnext_data::record::strings(Some(id_list))
                .filter(|id| id.ends_with("_b") == double)
                .collect();
            if stages.is_empty() {
                return Err(RuleError::internal("明烛试炼关卡池为空"));
            }
            let mut rng = SeededRng::new(seed(now, THEME, &format!("candleTrial|{event}")));
            Ok(Some(stages[rng_below(&mut rng, stages.len())].to_owned()))
        }
        _ => Ok(None),
    }
}

pub(in crate::rlv2) fn duel(stage: &str) -> bool {
    matches!(
        stage,
        "ro5_duel_1" | "ro5_duel_1_b" | "ro5_duel_2" | "ro5_duel_2_b" | "ro5_duel_2_c"
            | "ro5_duel_3" | "ro5_duel_4"
    )
}

pub(in crate::rlv2) fn trial(stage: &str) -> bool {
    stage.starts_with("ro5_fs_")
}

pub(in crate::rlv2) fn queued_stage(stage: &str) -> bool {
    matches!(
        stage,
        "ro5_dv_5" | RECALL_STAGE
            | "ro5_t_9_a" | "ro5_t_9_b" | "ro5_t_9_c" | "ro5_e_t_9_b" | "ro5_e_t_9_c"
            | "ro5_n_4_1" | "ro5_n_4_2" | "ro5_n_4_3" | "ro5_n_4_4" | "ro5_n_4_5" | "ro5_n_4_6"
    ) || trial(stage) || duel(stage)
}

pub(in crate::rlv2) fn enemy_hp_info(state: &mut PlayerState) -> Value {
    let ratio = crate::ext::ext_get(state, BODY_HP).and_then(|value| value.as_f64());
    match ratio {
        Some(ratio) => json!({SUI_BODY: ratio}),
        None => json!({}),
    }
}

pub(in crate::rlv2) fn settle_stele(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    fled_or_killed: bool,
    hp: Option<f64>,
    now: i64,
) -> Result<(), RuleError> {
    if !fled_or_killed && hp.is_none() {
        return Ok(());
    }
    let Some(constants) = detail.table("GameConst") else {
        return Ok(());
    };
    if constants.str("SpecialTrapId") != Some(SUI_BODY) {
        return Ok(());
    }
    let Some(stele) = constants.str("TrapRewardRelicId") else {
        return Ok(());
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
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
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
    Ok(())
}

pub(in crate::rlv2) fn relic_pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    rare: bool,
) -> Vec<String> {
    let archive = state.get(&["rlv2", "outer", THEME, "collect", "relic"]).unwrap_or_default();
    let held: BTreeSet<_> = current["inventory"]["relic"].as_object().into_iter()
        .flat_map(|items| items.values().filter_map(|item| item["id"].as_str()))
        .collect();
    dtnext_data::record::key_values(detail.list("Items"))
        .filter(|(id, row)| {
            row.i64("Type") == Some(9)
                && row.i64("Rarity").is_some_and(|r| r >= if rare { 3 } else { 2 })
                && !held.contains(*id)
                && !matches!(*id, TOWER | jiyuan_copper::relic_exchange::UPGRADED_LOCK)
                && id.starts_with("rogue_5_")
                && !id.contains("_boss_")
                && !id.starts_with("rogue_5_relic_final_")
                && !id.starts_with("rogue_5_relic_explore_")
                && (row.str("UnlockCondDesc").is_none_or(|desc| desc.trim().is_empty())
                    || archive[*id]["state"].as_i64().unwrap_or(0) >= 1)
        })
        .map(|(id, _)| id.to_owned())
        .collect()
}

pub(in crate::rlv2) fn pick_relics(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    rare: bool,
    random: u64,
    count: usize,
) -> Result<Vec<String>, RuleError> {
    let config = active_pool_config(state, THEME)?;
    let pool = relic_pool(state, detail, current, rare);
    Ok(pick_pool_n(random, &pool, count, config.as_ref(), PoolKind::ItemRelic))
}

pub(in crate::rlv2) fn battle_rewards(
    detail: &Record<'_>,
    stage: &str,
    now: i64,
    battle: &str,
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
    let mut rng = SeededRng::new(seed(now, THEME, &format!("battle-reward|{battle}")));
    let tickets = profession_tickets(detail);
    if !tickets.is_empty() {
        rewards.push(reward(rewards.len(), &tickets[rng_below(&mut rng, tickets.len())], 1));
    }
    rewards
}

pub(in crate::rlv2) fn profession_tickets(detail: &Record<'_>) -> Vec<String> {
    item_pool(detail, THEME, "ticket")
        .into_iter()
        .filter(|id| {
            id.strip_prefix("rogue_5_recruit_ticket_")
                .is_some_and(|id| {
                    matches!(
                        id,
                        "pioneer"
                            | "warrior"
                            | "tank"
                            | "sniper"
                            | "medic"
                            | "support"
                            | "caster"
                            | "special"
                    )
                })
        })
        .collect()
}

const SHOP_REFRESH_LIMIT: i64 = 3;
pub(in crate::rlv2) const WHISTLE: &str = "rogue_5_relic_explore_13";
pub(in crate::rlv2) const TOWER: &str = "rogue_5_relic_legacy_164";
pub(in crate::rlv2) const SHUTTLE: &str = "rogue_5_relic_explore_8";

pub(in crate::rlv2) fn offer_whistle(state: &mut PlayerState, current: &Value) -> bool {
    let path = ["rlv2", "run", "jiyuanWhistleOffered"];
    if crate::ext::ext_get(state, &path).is_some() || has_relic(current, WHISTLE) {
        return false;
    }
    run_counter_add(state, &["jiyuanWhistleOffered"], 1);
    true
}

fn sold_out(shop: &Value) -> bool {
    shop["goods"].as_array().is_some_and(|goods| {
        !goods.is_empty() && goods.iter().all(|good| good["count"] == 0)
    })
}

pub(in crate::rlv2) fn on_purchase(current: &Value, shop: &mut Value) {
    // 仅由最后一笔成功购买触发。额外次数随本店快照保存，刷新后恢复普通报价。
    if has_relic(current, SHUTTLE) && sold_out(shop) {
        shop["refreshCnt"] = json!(shop["refreshCnt"].as_i64().unwrap_or(0) + 1);
        shop["refreshCost"] = json!(0);
        shop["showRefresh"] = json!(true);
    }
}

pub(in crate::rlv2) fn refresh_quote(
    state: &mut PlayerState, current: &Value, shop: &Value, sky: bool,
) -> Option<i64> {
    let count = shop["refreshCnt"].as_i64()?;
    let free = shop["showRefresh"] == true && shop["refreshCost"] == 0 && sold_out(shop);
    if count <= 0 || count > shop_refresh_limit(state, sky) + i64::from(free) {
        return None;
    }
    Some(if free { 0 } else { shop_refresh_cost(current, count) })
}

pub(in crate::rlv2) fn next_shop_generation(state: &mut PlayerState) -> i64 {
    // 免费补货不改变普通次数，货架代数独立递增。
    crate::ext::ext_get_i64(state, &["rlv2", "run", "shopRefresh"]).unwrap_or(0).saturating_add(1)
}

pub(in crate::rlv2) fn shop_refresh_limit(state: &mut PlayerState, sky: bool) -> i64 {
    let skill = if sky { "rogue_5_outbuff_29" } else { "rogue_5_outbuff_5" };
    if learned(state, skill) { SHOP_REFRESH_LIMIT } else { 0 }
}

pub(in crate::rlv2) fn shop_refresh_cost(current: &Value, remaining: i64) -> i64 {
    if !(1..=SHOP_REFRESH_LIMIT).contains(&remaining) {
        return 0;
    }
    let extra = current["game"]["modeGrade"].as_i64().unwrap_or(0) >= 12;
    1 + SHOP_REFRESH_LIMIT - remaining + i64::from(extra)
}

pub(in crate::rlv2) fn is_sky_shop(current: &Value, zone: &str, node: &str) -> bool {
    zone.parse().ok()
        .and_then(|zone| super::super::portal::sky_node_kind(current, zone, node)) == Some("SHOP")
}

pub(in crate::rlv2) fn trade_hope(pkg: &Package, current: &Value, player: &mut Value, trigger: &str) {
    let id = "rogue_5_population";
    let amount: i64 = jiyuan_copper::active_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == trigger && buff.text("id").as_deref() == Some(id))
        .filter_map(|buff| buff.num("count"))
        .map(|amount| amount as i64)
        .sum();
    if amount > 0 {
        let gain = jiyuan_copper::gain_count(pkg, current, id, amount);
        let hope = &mut player["property"]["population"]["max"];
        *hope = json!(hope.as_i64().unwrap_or(0).saturating_add(gain));
    }
}

// 690cf020 只给出 SHOP_REFRESH_UPGRADE，缺少升档权重。每个随机藏品位补抽一次取高档。
pub(in crate::rlv2) fn upgrade_shop_relics(
    pkg: &Package, detail: &Record<'_>, current: &Value, specs: &mut [(String, i64)],
    pool: &[String], config: Option<&RunPoolConfig>, rng: &mut SeededRng,
) {
    if !jiyuan_copper::active_buffs(pkg, current).iter().any(|buff| {
        buff.key == "unlock_system" && buff.text("type").as_deref() == Some("SHOP_REFRESH_UPGRADE")
    }) {
        return;
    }
    let rarity = |id: &str| scrap::row(detail, "Items", id).and_then(|item| item.i64("Rarity"));
    let mut remaining: Vec<_> = pool.iter()
        .filter(|id| !specs.iter().any(|(item, _)| item == *id))
        .cloned().collect();
    for (id, _) in specs.iter_mut().filter(|(id, _)| pool.contains(id)) {
        let Some(index) = pool_index(rng, &remaining, config, PoolKind::ItemRelic) else { break };
        if rarity(&remaining[index]) > rarity(id) {
            std::mem::swap(id, &mut remaining[index]);
        }
    }
}

// 通宝降价概率未公开，暂在匹配币种和稀有度的货位间随机选一件。
// 午商梭和商贾分队按币种覆盖整架，重合取最低价。仅新生成的货架调用。
pub(in crate::rlv2) fn discount_shop(
    pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value], rng: &mut SeededRng,
) {
    let discounts = |buff: &RelicBuff| buff.key == "shop_discount_rarity";
    let fixed: Vec<_> = current["inventory"]["relic"].as_object().into_iter()
        .flat_map(serde_json::Map::values)
        .filter(|row| row["used"] != true)
        .filter_map(|row| row["id"].as_str())
        .flat_map(|id| relic_buffs(pkg, THEME, id).into_iter().flatten())
        .filter(discounts).collect();
    let random: Vec<_> = jiyuan_copper::active_buffs(pkg, current).into_iter()
        .filter(discounts).collect();
    if fixed.is_empty() && random.is_empty() {
        return;
    }
    let mut offers = Vec::new();
    for (index, good) in goods.iter_mut().enumerate() {
        let Some(base) = good["origCost"].as_i64().filter(|cost| *cost > 0) else { continue };
        let Some(rarity) = good["itemId"].as_str()
            .and_then(|id| scrap::row(detail, "Items", id))
            .and_then(|row| row.i64("Rarity"))
            .and_then(|value| pkg.enum_name("enum__Torappu_RoguelikeGameItemRarity", value))
        else { continue };
        let quote = |buff: &RelicBuff| {
            if buff.text("id").as_deref() != good["priceId"].as_str()
                || buff.text("rarity").as_deref() != Some(rarity)
            {
                return None;
            }
            let rate = 1.0 + buff.num("up")?;
            (rate > 0.0 && rate < 1.0).then(|| (base as f64 * rate).ceil() as i64)
        };
        let price = good["priceCount"].as_i64().unwrap_or(base);
        let fixed_price = fixed.iter().filter_map(quote).min().unwrap_or(price).min(price);
        if let Some(offer) = random.iter().filter_map(quote).min().filter(|n| *n < fixed_price) {
            offers.push((index, offer));
        }
        if fixed_price < price {
            good["priceCount"] = json!(fixed_price);
            good["displayPriceChg"] = json!(true);
        }
    }
    if !offers.is_empty() {
        let (index, price) = offers[rng_below(rng, offers.len())];
        goods[index]["priceCount"] = json!(price);
        goods[index]["displayPriceChg"] = json!(true);
    }
}

pub(in crate::rlv2) fn sky_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    zone: &str,
    node: &str,
    now: i64,
) -> Result<Value, RuleError> {
    if let Some(shop) = crate::ext::ext_get(state, &["rlv2", "run", "jiyuanShops", zone, node]) {
        return Ok(shop);
    }
    let visited = ["rlv2", "run", "jiyuanShopVisited"];
    let first = crate::ext::ext_get_i64(state, &visited).is_none();
    crate::ext::ext_set_i64(state, &visited, 1)?;
    let refreshes = shop_refresh_limit(state, true);
    let shop = sky_shop_stock(
        state, pkg, current, detail, zone, node, now, first, refreshes,
    )?;
    save_sky_shop(state, zone, node, &shop)?;
    Ok(shop)
}

pub(in crate::rlv2) fn sky_shop_stock(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    zone: &str,
    node: &str,
    now: i64,
    first: bool,
    refreshes: i64,
) -> Result<Value, RuleError> {
    let event_index = next_event_index(state)?;
    let round = if crate::ext::ext_get(state, &["rlv2", "run", "jiyuanShops", zone, node]).is_some() {
        next_shop_generation(state)
    } else {
        0
    };
    let pool_config = active_pool_config(state, THEME)?;
    let mut shop = build_shop_content(
        state,
        detail,
        pkg,
        current,
        THEME,
        zone.parse().unwrap_or_default(),
        &Value::Null,
        &[],
        now,
        event_index,
        super::super::shop::ShopRound::Direct(round),
        pool_config.as_ref(),
    );
    let hp = detail.table("GameConst")
        .and_then(|row| row.str("HpItemId"))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("界园内容包缺少生命支付物品"))?;
    let mut goods = Vec::new();
    let good = |index: &str, item: &str, price: i64| {
        json!({
            "index": index, "itemId": item, "count": 1, "priceId": hp,
            "priceCount": price, "origCost": price, "displayPriceChg": false
        })
    };
    if first {
        if ended(state, "any") && !has_relic(current, BOX) {
            goods.push(good("g_final", BOX, 5));
        }
        if !has_relic(current, TOWER) {
            goods.push(good("g_tower", TOWER, 3));
        }
    }
    if let Some(item) = shop["goods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["itemId"].as_str())
        .find(|id| id.contains("_relic_") && !id.contains("_final_") && !has_relic(current, id))
    {
        goods.push(good("g_relic", item, 3));
    }
    let stock_seed = format!("sky-shop|{zone}|{node}|{}", round + 1);
    let mut rng = SeededRng::new(seed(now, THEME, &stock_seed));
    let tickets: Vec<_> = item_pool(detail, THEME, "ticket").into_iter()
        .filter(|id| id.strip_prefix("rogue_5_recruit_ticket_").is_some_and(|suffix| {
            matches!(suffix, "pioneer" | "warrior" | "tank" | "sniper" | "medic" | "support" | "caster" | "special")
        })).collect();
    if let Some(index) = pool_index(&mut rng, &tickets, pool_config.as_ref(), item_pool_kind("ticket")) {
        let ticket = super::super::battle_reward::recruit_ticket_variant(
            pkg, current, THEME, &tickets[index], "shop",
        );
        goods.push(good("g_ticket", &ticket, 2));
    }
    if let Some((coin, _)) = super::super::jiyuan_copper::stock_coin(detail, now, &stock_seed, false) {
        goods.push(good("g_copper", &coin, 3));
    }
    // PRTS《岁的界园志异》只注明易与概率出售票券，690cf020 未提供概率。
    if rng_chance(&mut rng, 0.5) {
        goods.push(good("g_coupon", "rogue_5_divinationkit", 2));
    }
    discount_shop(pkg, detail, current, &mut goods, &mut rng);
    shop["goods"] = json!(goods);
    shop["canBattle"] = json!(false);
    shop["hasBoss"] = json!(false);
    shop["showRefresh"] = json!(refreshes > 0);
    shop["refreshCnt"] = json!(refreshes);
    shop["refreshCost"] = json!(shop_refresh_cost(current, refreshes));
    shop["bank"] =
        json!({"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0});
    Ok(shop)
}

pub(in crate::rlv2) fn save_sky_shop(
    state: &mut PlayerState,
    zone: &str,
    node: &str,
    shop: &Value,
) -> Result<(), RuleError> {
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "jiyuanShops", zone, node],
        shop.clone(),
    )
    .map(drop)
}

pub(in crate::rlv2) fn expedition_spec(choice: &str) -> Option<(&'static str, i64)> {
    match choice {
        "choice_ro5_scout_1" | "choice_ro5_spband_26" | "choice_ro5_spband1_23" => Some(("NORMAL", 0)),
        "choice_ro5_scout_3" | "choice_ro5_spband_5" | "choice_ro5_spband1_4" => Some(("CANDLE", 1)),
        "choice_ro5_scout_4" | "choice_ro5_scout_5" | "choice_ro5_lokksp_3" => Some(("GUIDED", 0)),
        _ => None,
    }
}

fn can_dispatch(current: &Value, inst: &str, kind: &str) -> bool {
    current["troop"]["expeditionDetails"].get(inst).is_none()
        && current["troop"]["chars"].get(inst).is_some_and(|ch| kind != "CANDLE" || !candled(ch))
}

pub(in crate::rlv2) fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> Result<(), RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("界园内容包缺失"))?;
    let mut player = current["player"].clone();
    let pending = player["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?;
    let id = pending
        .first()
        .filter(|event| event["type"].as_str() == Some("EXPEDITION"))
        .and_then(|event| event.pointer("/content/expedition/_choiceId"))
        .and_then(Value::as_str)
        .ok_or_else(|| RuleError::bad_request("没有待处理的先行一步"))?
        .to_owned();
    let (kind, cost) = expedition_spec(&id)
        .ok_or_else(|| RuleError::bad_request("无效的先行一步选项"))?;
    pending.remove(0);
    if !leave {
        let inst = choice
            .filter(|inst| can_dispatch(&current, inst, kind))
            .ok_or_else(|| RuleError::bad_request("无法派遣该干员"))?;
        if pending.first().and_then(|event| event["type"].as_str()) != Some("SCENE") {
            return Err(RuleError::internal("先行一步续幕缺失"));
        }
        let ty = match kind {
            "GUIDED" => GUIDED,
            "CANDLE" => 2,
            _ => 0,
        };
        if cost > 0 {
            let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
            if hp <= cost {
                return Err(RuleError::bad_request("目标生命不足"));
            }
            player["property"]["hp"]["current"] = json!(hp - cost);
        }
        current["troop"]["expedition"]
            .as_array_mut()
            .ok_or_else(|| RuleError::internal("先行一步队列无效"))?
            .push(json!(inst));
        current["troop"]["expeditionDetails"][inst] = json!(ty);
        let row = scrap::row(&detail, "Choices", &id)
            .ok_or_else(|| RuleError::internal("先行一步选项缺失"))?;
        let scene = row.str("NextSceneId").filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("先行一步续幕未配置"))?;
        let seq = next_event_index(state)?;
        player["pending"][0] =
            super::super::choice::chain_scene_event(&detail, &current, &player, scene, seq);
        set_event_seq(state, seq + 1)?;
        state.set_value(&["rlv2", "current", "troop"], current["troop"].take())?;
    }
    player["state"] = json!(
        if player["pending"].as_array().is_some_and(|p| p.is_empty()) {
            "WAIT_MOVE"
        } else {
            "PENDING"
        }
    );
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

pub(in crate::rlv2) fn validate_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    let retired = state.get(&["rlv2", "current", "troop", "expedition"]);
    let selected = squad_members(squad);
    if retired
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|id| selected.contains(id))
    {
        return Err(RuleError::bad_request("暂时离队的干员无法参战"));
    }
    Ok(())
}

fn promote_returning(state: &mut PlayerState, pkg: &Package, op: &mut Value) -> bool {
    if op["upgradeLimited"] != true {
        return false;
    }
    let Some(owned) = super::super::recruit::upgrade_source(state, pkg, op)
        .filter(|owned| owned["evolvePhase"] == 2) else {
        return false;
    };
    super::super::recruit::project_direct_upgrade(&owned, op);
    run_counter_add(state, &["upgradeChar"], 1);
    true
}

pub(in crate::rlv2) fn final_roster(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    choice: &str,
) -> Result<(), RuleError> {
    let chars = current
        .pointer("/troop/chars")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("当前队伍缺失"))?;
    let mut guided = Vec::new();
    let mut removed = Vec::new();
    let mut details = Map::new();
    for (inst, ch) in chars {
        let stays = if choice == "choice_ro5_end2_1" {
            candled(ch)
        } else {
            current["troop"]["expeditionDetails"][inst].as_i64() == Some(GUIDED)
        };
        if stays && choice == "choice_ro5_end3_1" {
            guided.push(inst.clone());
        } else if !stays {
            removed.push(json!(inst));
            details.insert(inst.clone(), json!(NON_GUIDED));
        }
    }
    if !guided.is_empty() {
        let mut back = Vec::new();
        for inst in guided {
            let upgraded = promote_returning(state, pkg, &mut current["troop"]["chars"][&inst]);
            back.push(json!({"instId": inst, "isUpgrade": upgraded, "isCure": false, "isCandle": false}));
        }
        current["troop"]["expeditionReturn"] = json!({"char": back, "rewards": []});
        current["troop"]["hasExpeditionReturn"] = json!(true);
    }
    if let Some(old) = current["troop"]["expeditionDetails"].as_object() {
        for inst in old.keys().filter(|inst| !details.contains_key(*inst)) {
            state.remove_value_with_delta(&[
                "rlv2",
                "current",
                "troop",
                "expeditionDetails",
                inst,
            ])?;
        }
    }
    current["troop"]["expedition"] = json!(removed);
    current["troop"]["expeditionDetails"] = json!(details);
    state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    Ok(())
}

pub(in crate::rlv2) fn filter_scene(state: &mut PlayerState, current: &Value, scene: &mut Value) {
    if let Some(rows) = scene["choices"].as_object_mut() {
        rows.retain(|id, _| show_choice(state, current, id) && super::super::portal::sky_trade_available(state, id));
    }
    if let Some(rows) = scene["choiceAdditional"].as_object_mut() {
        rows.retain(|id, _| show_choice(state, current, id) && super::super::portal::sky_trade_available(state, id));
    }
}

pub(in crate::rlv2) fn entry_ap(detail: &Record<'_>, feature: &str) -> Option<(String, i64)> {
    if !feature.starts_with("rogue_5_feature_ap_") {
        return None;
    }
    let row = scrap::row(detail, "Relics", feature)?;
    let buffs = row.list("Buffs")?;
    for i in 0..buffs.len() {
        let Some(buff) = buffs.table(i) else {
            continue;
        };
        if buff.str("Key") != Some("secret_into_reward_once") {
            continue;
        }
        let board = buff.list("Blackboard")?;
        let id = (0..board.len()).find_map(|n| {
            let part = board.table(n)?;
            (part.str("Key") == Some("id"))
                .then(|| part.str("ValueStr"))
                .flatten()
        })?;
        let count = (0..board.len()).find_map(|n| {
            let part = board.table(n)?;
            (part.str("Key") == Some("count"))
                .then(|| {
                    part.i64("Value")
                        .or_else(|| part.f32("Value").map(|v| v as i64))
                })
                .flatten()
        })?;
        return (count > 0).then(|| (id.to_owned(), count));
    }
    None
}

pub(in crate::rlv2) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    now: i64,
) -> Result<(), RuleError> {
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
    let bonuses = jiyuan_copper::active_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == "expedition_extra_pool_reward")
        .collect::<Vec<_>>();
    let mut rewards = Vec::new();
    let mut back = Vec::new();
    for (inst, ty) in orders {
        if !matches!(ty.as_i64(), Some(0 | 2)) && !(zone == 8 && ty.as_i64() == Some(NON_GUIDED)) {
            continue;
        }
        let Some(op) = current["troop"]["chars"].get_mut(&inst) else {
            continue;
        };
        let mut upgraded = false;
        if matches!(ty.as_i64(), Some(0 | 2)) {
            upgraded = promote_returning(state, pkg, op);
            // PRTS《岁的界园志异》先行一步仅列奖励种类，690cf020 未给基础数量，暂估每人 5 锭、2 票。
            let mut tickets = 2i64;
            let kind = if ty == 2 { "CANDLE" } else { "NORMAL" };
            let mut rng = SeededRng::new(seed(now, THEME, &format!("expedition|{zone}|{inst}")));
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
                super::super::training::candle_acquired(state, id)?;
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
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("界园内容包缺失"))?;
        for reward in &mut rewards {
            let before = player["property"]["gold"].as_i64().unwrap_or_default();
            grant_reward_item(state, pkg, THEME, &detail, player, current, reward, now)?;
            if reward["id"] == "rogue_5_gold" {
                reward["count"] = json!(player["property"]["gold"].as_i64().unwrap_or_default() - before);
            }
        }
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
    }
    if !back.is_empty() {
        current["troop"]["expeditionReturn"] = json!({"char": back, "rewards": rewards});
        current["troop"]["hasExpeditionReturn"] = json!(true);
        state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    }
    Ok(())
}

pub(in crate::rlv2) const BORROW_TICKET: &str = "rogue_5_recruit_ticket_only_candle";

pub(in crate::rlv2) fn set_candle(char: &mut Value) -> bool {
    if candled(char) {
        return false;
    }
    let mut buffs = char["charBuff"].as_array().cloned().unwrap_or_default();
    buffs.push(json!(CANDLE));
    char["charBuff"] = json!(buffs);
    true
}

pub(in crate::rlv2) fn candle_candidates(current: &Value) -> Vec<Value> {
    current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, ch)| !candled(ch))
        .enumerate()
        .map(|(i, (inst, ch))| {
            let mut choice = ch.clone();
            choice["instId"] = json!(i.to_string());
            choice["troopInstId"] = json!(inst);
            choice["population"] = json!(0);
            choice["isUpgrade"] = json!(false);
            set_candle(&mut choice);
            choice
        })
        .collect()
}

pub(in crate::rlv2) fn squad_members(squad: &Value) -> BTreeSet<String> {
    squad["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|slot| {
            let id = &slot["charInstId"];
            id.as_i64()
                .filter(|inst| *inst > 0)
                .map(|inst| inst.to_string())
                .or_else(|| {
                    id.as_str()
                        .filter(|s| s.parse::<u32>().is_ok_and(|n| n > 0))
                        .map(str::to_owned)
                })
        })
        .collect()
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct JiyuanBattleFacts {
    pub(in crate::rlv2) candle_survivors: Vec<String>,
    pub(in crate::rlv2) duel_candle_chars: Vec<String>,
    pub(in crate::rlv2) duel_result: i64,
    pub(in crate::rlv2) duel_group: i64,
    pub(in crate::rlv2) body_hp: Option<f64>,
    pub(in crate::rlv2) body_defeated: bool,
    pub(in crate::rlv2) gourd_kills: [i64; 3],
    pub(in crate::rlv2) gourd_escapes: i64,
    pub(in crate::rlv2) moving_gourd_kills: i64,
    pub(in crate::rlv2) sculpture_loot: i64,
    pub(in crate::rlv2) sculptures_alive: i64,
}

pub(in crate::rlv2) fn battle_report(report: &Value) -> JiyuanBattleFacts {
    let extra = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = extra
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v));
    let pairs = extra
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["Key"].as_str()?, &entry["Value"])));
    let mut survivors = BTreeSet::new();
    let mut challengers = BTreeSet::new();
    let mut facts = JiyuanBattleFacts::default();
    for (key, count) in keyed.chain(pairs).filter_map(|(key, value)| {
        value.as_i64().filter(|count| *count > 0).map(|count| (key, count.min(1_000)))
    }) {
        let mut parts = key.split(',');
        match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (
                Some("SIMPLE"),
                Some(SUI_BODY),
                Some("fifty_percent_hp" | "be_killed"),
                None,
                None,
            ) => {
                facts.body_defeated = true;
            }
            (Some("ATTRIBUTE"), Some(SUI_BODY), Some("HP_RATIO"), Some(ratio), None) => {
                if let Ok(ratio) = ratio.parse::<f64>() {
                    if (0.0..=1.0).contains(&ratio) {
                        facts.body_hp = Some(facts.body_hp.map_or(ratio, |old| old.min(ratio)));
                    }
                }
            }
            (Some("SIMPLE"), Some(id), Some(event), None, None)
                if super::super::jiyuan_combat::record_battle_loot(&mut facts, id, event, count) => {}
            (Some("SIMPLE"), Some(id), Some(event), None, None)
                if !id.is_empty() && id.len() <= 128 =>
            {
                match event {
                    "survive_candle_battle" => {
                        survivors.insert(id.to_owned());
                    }
                    "duel_candle_battle" => {
                        challengers.insert(id.to_owned());
                    }
                    _ => {}
                }
            }
            // 原生擂台的平局也会报告 WIN 和上擂名单，只有结果值 3 是真胜。
            (Some("DETAILED"), Some(group), Some(value), Some("rlv2_duel_result"), None)
                if group.parse::<u32>().is_ok() =>
            {
                if matches!(value, "1" | "2" | "3") {
                    let result = value.parse::<i64>().unwrap_or(0);
                    let group = group.parse::<i64>().unwrap_or(0);
                    if result > facts.duel_result || (result == facts.duel_result && group < facts.duel_group) {
                        facts.duel_result = result;
                        facts.duel_group = group;
                    }
                }
            }
            _ => {}
        }
    }
    facts.candle_survivors = survivors.into_iter().collect();
    facts.duel_candle_chars = challengers.into_iter().collect();
    facts
}

pub(in crate::rlv2) fn apply_battle_candles(
    state: &mut PlayerState,
    battle: &Value,
    survivors: &[String],
) -> Result<i64, RuleError> {
    if survivors.is_empty() {
        return Ok(0);
    }
    let Some(mut troop) = state.get(&["rlv2", "current", "troop"]) else {
        return Ok(0);
    };
    let normal = state
        .get(&["rlv2", "current", "game", "mode"])
        .and_then(|mode| mode.as_str().map(str::to_owned))
        .as_deref()
        == Some("NORMAL");
    let mut gained = 0;
    for inst in battle["candleSquad"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let Some(ch) = troop["chars"].get_mut(inst) else {
            continue;
        };
        if !survivors.iter().any(|id| ch["charId"].as_str() == Some(id)) {
            continue;
        }
        if set_candle(ch) {
            gained += 1;
            run_counter_add(state, &["candledChars"], 1);
            if normal {
                if let Some(char_id) = ch["charId"].as_str() {
                    super::super::training::candle_acquired(state, char_id)?;
                }
            }
        }
    }
    if gained > 0 {
        state.set_value(&["rlv2", "current", "troop"], troop)?;
    }
    Ok(gained)
}

pub(in crate::rlv2) fn project_sky_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
    let ids: Vec<_> = shop["goods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|good| good["count"].as_i64().unwrap_or(0) > 0)
        .filter_map(|good| good["itemId"].as_str())
        .collect();
    let data = &mut current["module"]["sky"]["zones"][zone]["nodes"][node];
    data["shopIsEmpty"] = json!(ids.is_empty());
    data["shopGoodIds"] = json!(ids);
    data["shopRefreshShow"] = shop["showRefresh"].clone();
    data["shopRefreshCnt"] = shop["refreshCnt"].clone();
    data["shopRefreshCost"] = shop["refreshCost"].clone();
}
