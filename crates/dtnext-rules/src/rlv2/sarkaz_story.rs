use super::*;

const THEME: &str = "rogue_4";
const DUEL: i64 = 262_144;
const BABEL: &str = "rogue_4_relic_final_1";
const HORN: &str = "rogue_4_relic_final_2";
const TIME_AND_LIGHT: &str = "rogue_4_relic_final_4";
const PETAL: &str = "rogue_4_relic_final_5";
const KARMA: &str = "rogue_4_relic_final_6";
const PREMONITION: &str = "rogue_4_relic_final_7";
const KEY: &str = "rogue_4_relic_final_11";
const ROLLING_ANCESTOR: &str = "rogue_4_relic_explore_7";
const IDEA: &str = "rogue_4_fragment_I_1";
const DESPAIR: &str = "rogue_4_fragment_D_20";
const REDEMPTION: &str = "rogue_4_fragment_D_21";
const CESSATION: &str = "rogue_4_fragment_D_22";
pub(super) const TRAVEL_ZONE: &str = "zone_portal_travel_1";

fn has(current: &Value, id: &str) -> bool {
    super::blackstream::has_relic(current, id)
}

fn ending_completed(state: &mut PlayerState, required: Option<&str>) -> bool {
    state
        .get(&["rlv2", "outer", THEME, "record", "endingCnt", "NORMAL"])
        .and_then(|counts| counts.as_object().cloned())
        .is_some_and(|counts| {
            counts.iter().any(|(id, count)| {
                id.starts_with("ro4_ending_")
                    && required.is_none_or(|required| required == id)
                    && count.as_i64().unwrap_or(0) > 0
            })
        })
}

fn fragment_count(current: &Value, id: &str) -> usize {
    current["module"]["fragment"]["fragments"]
        .as_object()
        .into_iter()
        .flat_map(|fragments| fragments.values())
        .filter(|item| item["id"].as_str() == Some(id) && item["used"].as_bool() != Some(true))
        .count()
}

fn holds_fragment(current: &Value, id: &str) -> bool {
    fragment_count(current, id) > 0
}

pub(super) fn scene(
    state: &mut PlayerState,
    current: &Value,
    node: &Value,
    zone: i64,
    node_index: &str,
    now: i64,
) -> Option<&'static str> {
    const BOUNDARY: [&str; 6] = [
        "scene_ro4_nportal1_enter",
        "scene_ro4_nportal2_enter",
        "scene_ro4_nportal3_enter",
        "scene_ro4_nportal4_enter",
        "scene_ro4_nportal5_enter",
        "scene_ro4_nportal6_enter",
    ];
    let kind = node["type"].as_i64()?;
    if kind == DUEL {
        return match node["stage"].as_str() {
            Some("ro4_duel_2") => Some("scene_ro4_sala2_enter"),
            Some("ro4_duel_3") => Some("scene_ro4_sala3_enter"),
            _ => Some("scene_ro4_sala1_enter"),
        };
    }
    if matches!(kind, EV_STORY | EV_STORY_HIDDEN) {
        if zone == 2 && node["pos"]["x"].as_i64() == Some(0) {
            return Some("scene_ro4_fin1_enter");
        }
        if kind == EV_STORY && zone == 5 && node["pos"]["x"].as_i64() == Some(6) {
            return Some("scene_ro4_end1_enter");
        }
        return Some("scene_ro4_eportal1_enter");
    }
    if kind == EV_PORTAL {
        return BOUNDARY.get(usize::try_from(zone - 1).ok()?).copied();
    }
    if kind == EV_SACRIFICE {
        return Some("scene_ro4_sacrifice1_enter");
    }
    if kind != 32 {
        return None;
    }
    let roll = seed(now, THEME, &format!("story|{zone}|{node_index}")) % 4;
    if roll != 0 {
        return None;
    }
    if zone == 4 {
        return Some("scene_ro4_normal8_enter");
    }
    if ending_completed(state, None) {
        for (fragment, scene) in [
            (CESSATION, "scene_ro4_fin6_enter"),
            (REDEMPTION, "scene_ro4_fin5_enter"),
            (DESPAIR, "scene_ro4_fin4_enter"),
        ] {
            if holds_fragment(current, fragment) {
                return Some(scene);
            }
        }
        if !has(current, PREMONITION)
            && !has(current, KEY)
            && !has(current, "rogue_4_relic_final_8")
            && !has(current, "rogue_4_relic_final_9")
            && !has(current, "rogue_4_relic_final_10")
        {
            return Some("scene_ro4_fin3_enter");
        }
    }
    if has(current, BABEL) && !has(current, "rogue_4_relic_final_3") {
        return Some("scene_ro4_fin2_enter");
    }
    None
}

pub(super) fn scene_options(scene_id: &str) -> Option<Vec<String>> {
    let stem = scene_id.strip_prefix("scene_ro4_")?;
    let (family, part) = stem.rsplit_once('_')?;
    let options: &[i64] = match (family, part) {
        ("fin1" | "fin3" | "end2", "enter") => &[1, 2],
        ("scout", "enter") => &[1, 2],
        ("scout", "1" | "2") => &[],
        ("normal8", "enter") => &[1, 2, 4],
        ("normal8", "1") => &[3],
        ("normal8", "2" | "3") => &[],
        ("fin2", "enter") => &[1, 2, 3, 4, 5],
        ("fin4" | "fin5" | "fin6", "enter") => &[1, 2, 3, 4],
        ("end1", "enter") => &[1, 2, 3, 4, 5, 6, 7, 8],
        ("sacrifice1", "enter") => &[1, 2, 3, 11],
        ("sacrifice1", "9") => &[9],
        ("sacrifice1", "14") => &[12],
        ("sala1" | "sala2" | "sala3", "enter") => &[1, 2],
        ("sala1" | "sala2" | "sala3", "1") => &[3, 4],
        ("sala1" | "sala2" | "sala3", "3") => &[5],
        ("bat5", "enter") => &[1, 2, 4],
        ("bat5", "1") => &[3],
        ("bat5", "2") => &[5],
        (family, part) if family.starts_with("nportal") || family.starts_with("eportal") => {
            match part {
                "enter" => &[1, 2],
                "1" => &[3],
                "2" => &[4],
                _ => &[],
            }
        }
        (family, _)
            if matches!(
                family,
                "fin1"
                    | "fin2"
                    | "fin3"
                    | "fin4"
                    | "fin5"
                    | "fin6"
                    | "end1"
                    | "end2"
                    | "sala1"
                    | "sala2"
                    | "sala3"
            ) =>
        {
            &[]
        }
        _ => return None,
    };
    if options.is_empty() {
        return Some(vec!["choice_leave".to_owned()]);
    }
    Some(
        options
            .iter()
            .map(|n| format!("choice_ro4_{family}_{n}"))
            .collect(),
    )
}

fn key_trade(choice: &str) -> Option<(&'static str, &'static str)> {
    match choice {
        "choice_ro4_fin4_1" | "choice_ro4_fin4_4" => Some((DESPAIR, "rogue_4_relic_final_8")),
        "choice_ro4_fin5_1" | "choice_ro4_fin5_4" => Some((REDEMPTION, "rogue_4_relic_final_9")),
        "choice_ro4_fin6_1" | "choice_ro4_fin6_4" => Some((CESSATION, "rogue_4_relic_final_10")),
        _ => None,
    }
}

fn idea_cost(choice: &str) -> i64 {
    match choice
        .strip_prefix("choice_ro4_")
        .and_then(|choice| choice.split_once('_'))
    {
        Some(("normal8", "2")) => 1,
        Some(("normal8", "1")) => 2,
        Some((family, "1")) if family.starts_with("nportal") || family.starts_with("eportal") => 2,
        Some((family, "4")) if family.starts_with("sala") => 2,
        _ => 0,
    }
}

pub(super) fn uses_idea(choice: &str) -> bool {
    idea_cost(choice) > 0
}

pub(super) fn show_choice(current: &Value, choice: &str) -> bool {
    if !choice.starts_with("choice_ro4_") {
        return true;
    }
    let babel = has(current, BABEL);
    let rolling = has(current, ROLLING_ANCESTOR);
    let karma = has(current, KARMA);
    if uses_idea(choice) {
        return fragment_count(current, IDEA) >= idea_cost(choice) as usize
            && (!choice.starts_with("choice_ro4_sala") || has(current, PETAL) && !karma);
    }
    if let Some((fragment, _)) = key_trade(choice) {
        return holds_fragment(current, fragment) && (choice.ends_with("_4") == has(current, KEY));
    }
    match choice {
        "choice_ro4_end1_1" => babel && !rolling && !karma,
        "choice_ro4_end1_2" => !rolling && !karma,
        "choice_ro4_end1_3" => babel && rolling && !karma,
        "choice_ro4_end1_4" => rolling && !karma,
        "choice_ro4_end1_5" => babel && !rolling && karma,
        "choice_ro4_end1_6" => !rolling && karma,
        "choice_ro4_end1_7" => babel && rolling && karma,
        "choice_ro4_end1_8" => rolling && karma,
        "choice_ro4_sacrifice1_2" | "choice_ro4_sacrifice1_9" => {
            !has(current, HORN) && !has(current, PETAL)
        }
        "choice_ro4_sacrifice1_11" | "choice_ro4_sacrifice1_12" => {
            !has(current, HORN) && !has(current, PETAL)
        }
        _ => true,
    }
}

pub(super) fn choice_condition(current: &Value, choice: &str) -> Option<bool> {
    (uses_idea(choice) || handles_reward(choice)).then(|| show_choice(current, choice))
}

pub(super) fn filter_options(state: &mut PlayerState, current: &Value, scene: &mut Value) {
    let id = scene["id"].as_str().unwrap_or_default();
    let crown_locked =
        id == "scene_ro4_fin1_enter" && !ending_completed(state, Some("ro4_ending_1"));
    let sacrifice_locked = id == "scene_ro4_sacrifice1_enter" && !ending_completed(state, None);
    let Some(choices) = scene["choices"].as_object_mut() else {
        return;
    };
    choices.retain(|choice, _| {
        (!crown_locked || choice != "choice_ro4_fin1_1")
            && (!sacrifice_locked
                || !matches!(
                    choice.as_str(),
                    "choice_ro4_sacrifice1_2" | "choice_ro4_sacrifice1_11"
                ))
            && (uses_idea(choice) || show_choice(current, choice))
    });
    let shown: Vec<_> = choices.keys().cloned().collect();
    if let Some(additional) = scene["choiceAdditional"].as_object_mut() {
        additional.retain(|choice, _| shown.contains(choice));
    }
}

pub(super) fn handles_reward(choice: &str) -> bool {
    key_trade(choice).is_some()
        || matches!(
            choice,
            "choice_ro4_fin1_1" | "choice_ro4_sacrifice1_9" | "choice_ro4_sacrifice1_12"
        )
}

fn set_destination(player: &mut Value, ending: &str) {
    if player["toEnding"].as_str() != Some(ending) {
        player["toEnding"] = json!(ending);
        player["chgEnding"] = json!(true);
    }
}

pub(super) fn apply_choice(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    now: i64,
) -> Result<bool, RuleError> {
    let cost = idea_cost(choice);
    if cost > 0 {
        super::sarkaz::consume_item(current, IDEA, cost)?;
    }
    if let Some((fragment, relic)) = key_trade(choice) {
        super::sarkaz::consume_item(current, fragment, 1)?;
        if !has(current, KEY) {
            gain_exploration_relic(state, pkg, current, THEME, KEY, now)?;
        }
        if !has(current, relic) {
            gain_exploration_relic(state, pkg, current, THEME, relic, now)?;
        }
        set_destination(player, "ro4_ending_5");
    }
    match choice {
        "choice_ro4_normal8_3" if player["cursor"]["zone"].as_i64() != Some(4) => {
            return Err(RuleError::bad_request("变幻之城只可从或然歧域进入"));
        }
        "choice_ro4_fin1_1" => {
            if !ending_completed(state, Some("ro4_ending_1")) {
                return Err(RuleError::bad_request("尚未完成憧憬未来"));
            }
            for id in ["rogue_4_fragment_D_01", "rogue_4_fragment_D_02"] {
                super::sarkaz::add_fragment(state, pkg, current, id, now)?;
            }
        }
        "choice_ro4_sacrifice1_9" => gain_exploration_relic(state, pkg, current, THEME, HORN, now)?,
        "choice_ro4_sacrifice1_12" => {
            player["property"]["gold"] = json!(0);
            gain_exploration_relic(state, pkg, current, THEME, PETAL, now)?;
        }
        "choice_ro4_end2_1" if !has(current, KEY) => set_destination(player, "ro4_ending_3"),
        choice if choice.starts_with("choice_ro4_end1_") => {
            let babel = matches!(
                choice,
                "choice_ro4_end1_1"
                    | "choice_ro4_end1_3"
                    | "choice_ro4_end1_5"
                    | "choice_ro4_end1_7"
            );
            let stage = fifth_floor_boss(current, babel);
            let nodes = current["map"]["zones"]["5"]["nodes"]
                .as_object_mut()
                .ok_or_else(|| RuleError::internal("虚实疆界地图缺失"))?;
            for node in nodes
                .values_mut()
                .filter(|node| node["type"].as_i64() == Some(4))
            {
                node["stage"] = json!(stage);
            }
            if let Some(ending) = stage_ending(current, 5, stage) {
                set_destination(player, ending);
            }
            return Ok(true);
        }
        _ => {}
    }
    Ok(false)
}

pub(super) fn duel_stage(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro4_sala1_3" => Some("ro4_duel_1"),
        "choice_ro4_sala2_3" => Some("ro4_duel_2"),
        "choice_ro4_sala3_3" => Some("ro4_duel_3"),
        "choice_ro4_sala1_5" | "choice_ro4_sala2_5" | "choice_ro4_sala3_5" => Some("ro4_duel_b"),
        _ => None,
    }
}

pub(super) fn forced_reroll(current: &Value, zone_key: &str) -> Option<i64> {
    let zone = zone_key
        .strip_prefix("zone_")
        .unwrap_or(zone_key)
        .parse::<i64>()
        .ok()?;
    ((1..=5).contains(&zone) && has(current, HORN) && !has(current, TIME_AND_LIGHT))
        .then_some(EV_STORY_HIDDEN)
}

fn fifth_floor_boss(current: &Value, babel: bool) -> &'static str {
    match (babel, has(current, ROLLING_ANCESTOR), has(current, KARMA)) {
        (false, false, false) => "ro4_b_4",
        (false, true, false) => "ro4_b_4_b",
        (false, false, true) => "ro4_b_4_c",
        (false, true, true) => "ro4_b_4_d",
        (true, false, false) => "ro4_b_5",
        (true, true, false) => "ro4_b_5_b",
        (true, false, true) => "ro4_b_5_c",
        (true, true, true) => "ro4_b_5_d",
    }
}

pub(super) fn configure_floor(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    map: &mut Value,
) {
    configure_nodes(state, current, zone, &mut map["zones"][zone.to_string()]);
}

fn configure_nodes(state: &mut PlayerState, current: &Value, zone: i64, map_zone: &mut Value) {
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let Some(nodes) = map_zone.get_mut("nodes").and_then(Value::as_object_mut) else {
        return;
    };
    for node in nodes.values_mut() {
        match node["type"].as_i64() {
            Some(4) if zone == 5 => node["stage"] = json!(fifth_floor_boss(current, false)),
            Some(EV_SACRIFICE) if !buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_9") => {
                node["type"] = json!(32)
            }
            Some(EV_PORTAL) if !buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_7") => {
                node["type"] = json!(32)
            }
            Some(EV_EXPEDITION) if !buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_8") => {
                node["type"] = json!(32)
            }
            _ => {}
        }
        if !matches!(
            node["type"].as_i64(),
            Some(4 | EV_PORTAL | EV_STORY | EV_STORY_HIDDEN | 131_072)
        ) {
            node["refresh"] = json!({"usedCount":0,"count":1,"cost":1});
        }
    }
}

pub(super) fn is_travel(current: &Value, zone: i64) -> bool {
    current["map"]["zones"][zone.to_string()]["id"].as_str() == Some(TRAVEL_ZONE)
}

pub(super) fn stage_pool_floor(current: &Value, zone: i64) -> i64 {
    let id = current["map"]["zones"][zone.to_string()]["id"]
        .as_str()
        .unwrap_or_default();
    if matches!(id, TRAVEL_ZONE | "zone_portal_end_1" | "zone_portal_end_2") {
        return 4;
    }
    id.strip_prefix("zone_")
        .and_then(|id| id.rsplit('_').next())
        .and_then(|floor| floor.parse().ok())
        .unwrap_or(zone)
}

pub(super) fn enter_travel(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
    zone: i64,
) {
    let key = zone.to_string();
    let mut map_zone = current["map"]["zones"][&key].take();
    configure_nodes(state, current, 4, &mut map_zone);
    current["map"]["zones"][key] = map_zone;
    if current["module"]["disaster"]["curDisaster"].is_null() {
        generate_disaster(pkg, current, now, zone, "entry", Some("rogue_4_disaster_9"));
    }
}

pub(super) fn next_floor(current: &Value, zone: i64) -> i64 {
    if is_travel(current, zone) {
        return 5;
    }
    match zone {
        5 if has(current, KARMA) => 7,
        5 if has(current, TIME_AND_LIGHT) => 6,
        5..=7 if has(current, KEY) => 8,
        _ => zone + 1,
    }
}

pub(super) fn stage_ending(current: &Value, zone: i64, stage: &str) -> Option<&'static str> {
    match (zone, stage) {
        (5, _) if has(current, TIME_AND_LIGHT) || has(current, KARMA) || has(current, KEY) => None,
        (5, "ro4_b_4" | "ro4_b_4_b" | "ro4_b_4_c" | "ro4_b_4_d") => Some("ro4_ending_1"),
        (5, "ro4_b_5" | "ro4_b_5_b" | "ro4_b_5_c" | "ro4_b_5_d") => Some("ro4_ending_2"),
        (6..=7, _) if has(current, KEY) => None,
        (6, "ro4_b_6") => Some("ro4_ending_3"),
        (7, "ro4_b_7") => Some("ro4_ending_4"),
        (8, "ro4_b_8") => Some("ro4_ending_5"),
        _ => None,
    }
}

pub(super) fn battle_story(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    stage: &str,
    outcome: &super::battle::BattleOutcome,
    now: i64,
) -> Result<bool, RuleError> {
    if outcome
        .enemy_kills
        .get("enemy_2091_skzgds")
        .copied()
        .unwrap_or(0)
        > 0
    {
        let zone = current["player"]["cursor"]["zone"].as_i64().unwrap_or(1);
        generate_disaster(
            pkg,
            current,
            now,
            zone,
            "window",
            Some("rogue_4_disaster_8"),
        );
    }
    if stage == "ro4_duel_b"
        && outcome
            .enemy_kills
            .get("enemy_2090_skzjbc")
            .copied()
            .unwrap_or(0)
            >= 2
        && !has(current, KARMA)
    {
        gain_exploration_relic(state, pkg, current, THEME, KARMA, now)?;
        return Ok(true);
    }
    if has(current, PREMONITION)
        && outcome
            .enemy_kills
            .get("enemy_2093_skzams")
            .copied()
            .unwrap_or(0)
            > 0
    {
        if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
            relics.retain(|_, item| item["id"].as_str() != Some(PREMONITION));
        }
        super::sarkaz::add_fragment(state, pkg, current, DESPAIR, now)?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn advance_disaster(
    pkg: &Package,
    current: &mut Value,
    now: i64,
    zone: i64,
    node_index: &str,
) {
    let active = &current["module"]["disaster"];
    if active["curDisaster"].is_string() {
        let steps = active["disperseStep"]
            .as_i64()
            .unwrap_or(0)
            .saturating_sub(1);
        if steps > 0 {
            current["module"]["disaster"]["disperseStep"] = json!(steps);
        } else {
            current["module"]["disaster"] = json!({"curDisaster":null,"disperseStep":0});
        }
        return;
    }
    generate_disaster(pkg, current, now, zone, node_index, None);
}

fn generate_disaster(
    pkg: &Package,
    current: &mut Value,
    now: i64,
    zone: i64,
    node_index: &str,
    forced: Option<&str>,
) {
    let mut rng = SeededRng::new(seed(now, THEME, &format!("disaster|{zone}|{node_index}")));
    let mut rate = 30.0;
    let mut duration = if forced == Some("rogue_4_disaster_8") {
        6
    } else {
        5
    };
    let hidden = is_travel(current, zone);
    let floor = stage_pool_floor(current, zone);
    if let Some(relics) = current["inventory"]["relic"].as_object() {
        for relic in relics.values().filter_map(|relic| relic["id"].as_str()) {
            for buff in relic_buffs(pkg, THEME, relic).into_iter().flatten() {
                for (key, value, text) in buff.entries {
                    if buff.key == "disaster_rate_up" && key == "rate" {
                        let position = usize::try_from(floor - 1).unwrap_or(0);
                        let bonus = text
                            .as_deref()
                            .and_then(|rates| rates.split(',').nth(position))
                            .and_then(|value| value.parse::<f64>().ok())
                            .unwrap_or_default();
                        rate += bonus * 100.0;
                    }
                    if buff.key == "extend_disaster" && key == "step" {
                        duration += value.unwrap_or_default() as i64;
                    }
                }
            }
        }
    }
    if forced.is_none() && (rng_below(&mut rng, 100) as f64) >= rate {
        return;
    }
    let required = forced.or(hidden.then_some("rogue_4_disaster_9"));
    let grade = current["game"]["modeGrade"].as_i64().unwrap_or(0);
    let level = 1 + i64::from(grade >= 6) + i64::from(grade >= 12);
    let Some(rows) = pkg
        .record(RLV2_TABLE, RLV2_MODULES, THEME)
        .and_then(|module| module.table("Disaster"))
        .and_then(|disaster| disaster.list("DisasterData"))
    else {
        return;
    };
    let candidates = (0..rows.len())
        .filter_map(|index| {
            let entry = rows.table(index)?;
            let row = entry.table("Value")?;
            let kind = row.str("Type")?;
            (row.i64("Level") == Some(level)
                && required.map_or(
                    !matches!(kind, "rogue_4_disaster_8" | "rogue_4_disaster_9"),
                    |id| id == kind,
                ))
            .then(|| entry.str("Key"))?
        })
        .collect::<Vec<_>>();
    if !candidates.is_empty() {
        let id = candidates[rng_below(&mut rng, candidates.len())];
        current["module"]["disaster"] = json!({"curDisaster":id,"disperseStep":duration.max(1)});
    }
}

pub(super) fn disaster_runes(current: &Value) -> Vec<Value> {
    let Some((kind, grade)) = current["module"]["disaster"]["curDisaster"]
        .as_str()
        .and_then(|id| id.strip_prefix("rogue_4_disaster_"))
        .and_then(|id| id.split_once('_'))
    else {
        return Vec::new();
    };
    let phase = match grade {
        "a" => 0,
        "b" => 1,
        "c" => 2,
        _ => return Vec::new(),
    };
    let rune = |key: &str, blackboard: Value| json!({"key":key,"blackboard":blackboard});
    // 2025-01-20 moveAndBattleStart 抓包给出 C 阶战斗符文；各档数值按内容包 DisasterData。
    match kind {
        "1" => {
            let scale = [1.0, 1.5, 2.0][phase];
            vec![
                rune(
                    "level_hidden_group_enable",
                    json!([{"key":"key","valueStr":"calamity"}]),
                ),
                rune(
                    "char_attribute_mul",
                    json!([
                        {"key":"selector.profession","valueStr":"trap"},
                        {"key":"selector.char","valueStr":"trap_760_skztzs"},
                        {"key":"max_hp","value":scale}
                    ]),
                ),
                rune(
                    "enemy_attribute_mul",
                    json!([
                        {"key":"selector.enemy","valueStr":"enemy_2073_skzrck"},
                        {"key":"max_hp","value":scale}
                    ]),
                ),
            ]
        }
        "2" => vec![rune(
            "global_buff_normal",
            json!([
                {"key":"key","valueStr":"enemy_atk_down"},
                {"key":"selector.tag","valueStr":"sarkaz"},
                {"key":"atk","value":([1.2, 1.35, 1.5][phase])}
            ]),
        )],
        "3" => vec![rune(
            "global_buff_normal",
            json!([
                {"key":"key","valueStr":"deploy_damage_except_trap[once]"},
                {"key":"hp_ratio","value":([0.25, 0.5, 0.7][phase])}
            ]),
        )],
        "4" => vec![rune(
            "char_attribute_add",
            json!([{"key":"cost","value":([2, 3, 5][phase])}]),
        )],
        "5" => vec![rune(
            "global_buff_normal",
            json!([
                {"key":"key","valueStr":"enemy_max_hp_down"},
                {"key":"max_hp","value":([1.2, 1.3, 1.5][phase])}
            ]),
        )],
        "6" => vec![rune(
            "level_char_limit_add",
            json!([{"key":"value","value":([-1, -2, -3][phase])}]),
        )],
        "8" => vec![rune(
            "char_attribute_mul",
            json!([{"key":"max_hp","value":([0.2, 0.3, 0.5][phase])}]),
        )],
        _ => Vec::new(),
    }
}
