use super::super::*;

const THEME: &str = "rogue_1";
const DOLL: &str = "rogue_1_relic_m16";
const SCISSORS: &str = "rogue_1_relic_m17";
const LETTER: &str = "rogue_1_relic_m18";
const SCARF: &str = "rogue_1_relic_m19";
const ACTOR: &str = "rogue_1_relic_m20";
const INSIGHT: &str = "rogue_1_relic_m21";
const DANCE: &str = "rogue_1_relic_n01";
const OPENING: &str = "rogue_1_relic_n02";
const ENDINGS: [&str; 4] = ["ro_ending_1", "ro_ending_2", "ro_ending_3", "ro_ending_4"];

pub(in crate::rlv2) fn route_item(id: &str) -> bool {
    matches!(id, DOLL | SCISSORS | LETTER | SCARF | ACTOR | INSIGHT | DANCE | OPENING)
}

pub(in crate::rlv2) fn route_scene(id: &str) -> bool {
    ["side1", "side2", "side3", "hidden1", "hidden2", "writer1", "writer2"]
        .iter()
        .any(|family| id.strip_prefix("scene_")
            .and_then(|rest| rest.split_once('_'))
            .is_some_and(|(name, _)| name == *family))
}

pub(in crate::rlv2) fn choices(scene: &str) -> Option<Vec<String>> {
    if let Some((family, step)) = scene.strip_prefix("scene_").and_then(|id| id.rsplit_once('_')) {
        if matches!(family, "bat1" | "bat2" | "bat3" | "bat4" | "t1" | "t2" | "t3" | "t4") {
            return match step {
                "enter" => Some(vec![format!("choice_{family}_1"), format!("choice_{family}_2")]),
                "1" => Some(vec![format!("choice_{family}_3")]),
                _ => Some(vec!["choice_leave".into()]),
            };
        }
    }
    let (family, ids): (&str, &[u8]) = match scene {
        "scene_side1_enter" => ("side1", &[1, 2]),
        "scene_side1_1" => ("side1", &[3]),
        "scene_side2_enter" => ("side2", &[1, 5]),
        "scene_side2_1" => ("side2", &[2, 5]),
        "scene_side2_2" => ("side2", &[3, 5]),
        "scene_side2_3" => ("side2", &[4]),
        "scene_side3_enter" => ("side3", &[1]),
        "scene_hidden1_enter" => ("hidden1", &[1, 2]),
        "scene_hidden2_enter" => ("hidden2", &[1, 2]),
        "scene_writer1_enter" => ("writer1", &[1, 2]),
        "scene_writer1_1" => ("writer1", &[3]),
        "scene_writer2_enter" => ("writer2", &[1, 2]),
        "scene_writer2_1" => ("writer2", &[3]),
        "scene_rest_enter" => ("rest", &[1, 2, 3, 4]),
        "scene_treasure1_enter" => ("treasure1", &[1]),
        "scene_treasure2_enter" => ("treasure2", &[1, 2]),
        "scene_rest_1" | "scene_rest_2" | "scene_rest_3" | "scene_rest_4"
        | "scene_treasure1_1" | "scene_treasure2_1" => return Some(vec!["choice_leave".into()]),
        _ if route_scene(scene) => return Some(vec!["choice_leave".into()]),
        _ => return None,
    };
    Some(ids.iter().map(|index| format!("choice_{family}_{index}")).collect())
}

pub(in crate::rlv2) fn event_battle(choice: &str, now: i64, event_index: &str) -> Option<&'static str> {
    match choice {
        "choice_bat1_3" => {
            let stages = ["ro1_e_1_1", "ro1_e_1_2", "ro1_e_1_3", "ro1_e_1_4"];
            let mut rng = SeededRng::new(seed(now, THEME, &format!("sleeping-statue|{event_index}")));
            Some(stages[rng_below(&mut rng, stages.len())])
        }
        "choice_bat2_3" => Some("ro1_ev_2"),
        "choice_bat3_3" => Some("ro1_ev_1"),
        "choice_bat4_3" => Some("ro1_ev_3"),
        "choice_t1_3" => Some("ro1_t_1"),
        "choice_t2_3" => Some("ro1_t_2"),
        "choice_t3_3" => Some("ro1_t_3"),
        "choice_t4_3" => Some("ro1_t_4"),
        "choice_writer1_3" => Some("ro1_ev_4"),
        "choice_writer2_3" => Some("ro1_ev_5"),
        _ => None,
    }
}

fn has(current: &Value, id: &str) -> bool {
    super::super::blackstream_mechanics::has_relic(current, id)
}

fn clear(outer: &Value, ending: &str) -> bool {
    let recorded = outer.pointer("/record/bandCnt").and_then(Value::as_object)
        .into_iter().flat_map(Map::values)
        .any(|row| row[ending].as_i64().unwrap_or(0) > 0);
    let archived = outer.pointer("/record/history").and_then(Value::as_array)
        .into_iter().flatten()
        .any(|row| row["ending"].as_str() == Some(ending)
            && row["result"].as_i64() == Some(1) && row["mode"].as_str() != Some("EASY"));
    recorded || archived
}

pub(in crate::rlv2) fn scene(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    node_type: i64,
    node_index: &str,
    pool_config: Option<&RunPoolConfig>,
) -> Result<Option<&'static str>, RuleError> {
    if node_type != 32 || !(1..=5).contains(&zone) {
        return Ok(None);
    }
    let outer = state.get(&["rlv2", "outer", THEME]).unwrap_or_default();
    let grade = current.pointer("/game/equivalentGrade").and_then(Value::as_i64).unwrap_or(0);
    let doll = has(current, DOLL);
    let scissors = has(current, SCISSORS);
    let scarf = has(current, SCARF);
    let actor = has(current, ACTOR);
    let dance = has(current, DANCE);
    let challenge = current.pointer("/game/mode").and_then(Value::as_str) == Some("CHALLENGE");
    let eligible = [
        ("scene_side1_enter", zone <= 4 && !doll && (challenge || clear(&outer, ENDINGS[0])), 2),
        ("scene_side2_enter", doll && !scissors, 2),
        ("scene_side3_enter", scissors && !has(current, LETTER), 2),
        ("scene_hidden1_enter", zone <= 3 && !scarf && (challenge || clear(&outer, ENDINGS[1])), 3),
        ("scene_hidden2_enter", zone == 5 && actor && !has(current, INSIGHT), 3),
        ("scene_writer1_enter", (2..=3).contains(&zone) && !dance
            && (challenge || ENDINGS.iter().any(|ending| clear(&outer, ending))), 3),
        ("scene_writer2_enter", zone >= 2 && dance && !has(current, OPENING), 3),
    ];
    // 保持普通不期而遇占多数。正式调查 10 级起，大锁线权重翻倍，另外两条线翻三倍。
    let mut candidates = Vec::new();
    for (id, available, multiplier) in eligible {
        if available
            && pool_config.and_then(|config| config.weight(PoolKind::Scene, id)) != Some(0)
            && crate::ext::ext_get_i64(state, &["rlv2", "run", "phantomScenes", id]).is_none()
        {
            candidates.extend(std::iter::repeat_n(id, if grade >= 10 { multiplier } else { 1 }));
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let start = current.pointer("/game/start").and_then(Value::as_i64).unwrap_or(0);
    let mut rng = SeededRng::new(seed(start, THEME, &format!("route|{zone}|{node_index}")));
    let pick = rng_below(&mut rng, candidates.len() + 5);
    let Some(&id) = candidates.get(pick) else {
        return Ok(None);
    };
    crate::ext::ext_set_i64(state, &["rlv2", "run", "phantomScenes", id], 1)?;
    Ok(Some(id))
}

pub(in crate::rlv2) fn set_floor_boss(current: &Value, generated: &mut Value, zone: i64) {
    if zone == 5 && current.pointer("/game/predefined").and_then(Value::as_str)
        == Some("rogue_1_challenge_11")
    {
        return;
    }
    let stage = match zone {
        5 if has(current, DOLL) => "ro1_b_7",
        5 => "ro1_b_6",
        6 if has(current, OPENING) => "ro1_b_9",
        6 => "ro1_b_8",
        _ => return,
    };
    if let Some(nodes) = generated["zones"][zone.to_string()]["nodes"].as_object_mut() {
        for node in nodes.values_mut().filter(|node| node["type"].as_i64() == Some(4)) {
            node["stage"] = json!(stage);
        }
    }
}

pub(in crate::rlv2) fn continues(current: &Value) -> bool {
    has(current, OPENING) || has(current, INSIGHT)
}

pub(in crate::rlv2) fn update_route(current: &Value, player: &mut Value) {
    let ending = if has(current, OPENING) {
        ENDINGS[3]
    } else if has(current, INSIGHT) {
        ENDINGS[2]
    } else if has(current, DOLL) {
        ENDINGS[1]
    } else {
        ENDINGS[0]
    };
    if player["toEnding"].as_str() != Some(ending) {
        player["toEnding"] = json!(ending);
        player["chgEnding"] = json!(true);
    }
}

pub(in crate::rlv2) fn stage_ending(current: &Value, zone: i64, stage: &str) -> Option<&'static str> {
    match (zone, stage) {
        (5, "ro1_b_6") if !continues(current) => Some(ENDINGS[0]),
        (5, "ro1_b_7") if !continues(current) => Some(ENDINGS[1]),
        (6, "ro1_b_8") => Some(ENDINGS[2]),
        (6, "ro1_b_9") => Some(ENDINGS[3]),
        _ => None,
    }
}

pub(in crate::rlv2) fn battle_rewards(current: &Value, stage: &str, zone: i64, rewards: &mut Vec<Value>) {
    let item = match stage {
        "ro1_ev_4" => DANCE,
        "ro1_ev_5" => OPENING,
        "ro1_b_1" | "ro1_b_2" | "ro1_b_3" | "ro1_b_4" | "ro1_b_5"
            if zone == 3 && has(current, SCARF) => ACTOR,
        _ => return,
    };
    if !has(current, item) {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":item,"count":1,"sub":0}]}));
    }
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outer: &mut Value,
    brief: &Value,
    record: &Value,
    success: bool,
) -> Result<(), RuleError> {
    let mode = brief["mode"].as_str().unwrap_or_default();
    if !matches!(mode, "NORMAL" | "EASY" | "HARD") {
        return Ok(());
    }
    super::super::phantom_opening::record_normal_exploration(state, current, outer)?;
    let count = &mut outer["record"]["modeCnt"][mode];
    *count = json!(count.as_i64().unwrap_or(0).saturating_add(1));
    if mode == "EASY" {
        return Ok(());
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Err(RuleError::internal("古堡主题内容缺失"));
    };
    let grade = if mode == "HARD" { 4 } else { brief["modeGrade"].as_i64().unwrap_or(0) };
    let ending = brief["ending"].as_str().filter(|id| ENDINGS.contains(id));
    if success {
        if let Some(ending) = ending {
            if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
                let count = &mut outer["record"]["bandCnt"][band][ending];
                *count = json!(count.as_i64().unwrap_or(0).saturating_add(1));
                let highest = &mut outer["record"]["bandGrade"][band][ending];
                *highest = json!(highest.as_i64().unwrap_or(0).max(grade));
            }
            outer["collect"]["mode"]["CHALLENGE"]["state"] = json!(1);
        }
    }
    if let Some(rows) = detail.list("Difficulties") {
        for row in (0..rows.len()).filter_map(|i| rows.table(i)) {
            if row.i64("ModeDifficulty") != Some(mode_id("NORMAL")) {
                continue;
            }
            let id = row.i64("Grade").unwrap_or(0);
            let entry = &mut outer["collect"]["modeGrade"]["NORMAL"][id.to_string()];
            let status = entry["state"].as_i64().unwrap_or(0);
            let next = if success && id <= grade {
                2
            } else if id <= 3 || (success && id == grade.saturating_add(1)) {
                1
            } else {
                0
            };
            entry["state"] = json!(status.max(next));
        }
    }
    for id in record["relicList"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if roguelike_item_type(pkg, &detail, id).as_deref() == Some("RELIC") {
            outer["collect"]["relic"][id] = json!({"state":2,"progress":[]});
        }
    }
    for (id, unlocked) in [
        (DOLL, clear(outer, ENDINGS[0])),
        (SCARF, clear(outer, ENDINGS[1])),
        (DANCE, ENDINGS.iter().any(|ending| clear(outer, ending))),
    ] {
        if unlocked && outer["collect"]["relic"][id]["state"].as_i64().unwrap_or(0) == 0 {
            outer["collect"]["relic"][id] = json!({"state":1,"progress":[]});
        }
    }
    unlock_bands(state, current, outer, brief, record, success)
}

fn unlock_bands(
    state: &mut PlayerState,
    current: &Value,
    outer: &mut Value,
    brief: &Value,
    record: &Value,
    success: bool,
) -> Result<(), RuleError> {
    let mut total = |name: &str| -> Result<i64, RuleError> {
        let path = ["rlv2", "progress", THEME, name];
        let added = crate::ext::ext_get_i64(state, &["rlv2", "run", name]).unwrap_or(0);
        let new = crate::ext::ext_get_i64(state, &path).unwrap_or(0).saturating_add(added);
        crate::ext::ext_set_i64(state, &path, new)?;
        Ok(new)
    };
    let reached_4 = current.pointer("/map/zones/4").is_some();
    let hp = brief.pointer("/endProperty/hp").and_then(Value::as_i64).unwrap_or(0);
    let profession = |id: &str| record["cntRecruitProfession"][id].as_i64().unwrap_or(0);
    let count = record["cntRecruitChar"].as_i64().unwrap_or(0);
    for (id, unlocked) in [
        (2, reached_4),
        (3, total("goldGained")? >= 200),
        (4, success && hp >= 10),
        (5, success && profession("PIONEER") + profession("WARRIOR") >= 5),
        (6, success && profession("TANK") + profession("SUPPORT") >= 5),
        (7, success && profession("MEDIC") + profession("SNIPER") >= 5),
        (8, success && profession("CASTER") + profession("SPECIAL") >= 5),
        (9, total("phantomExp")? >= 1000),
        (10, success && count >= 20),
    ] {
        if unlocked {
            let entry = &mut outer["collect"]["band"][format!("rogue_1_band_{id}")];
            if entry["state"].as_i64().unwrap_or(0) == 0 {
                *entry = json!({"state":1,"progress":null});
            }
        }
    }
    Ok(())
}
