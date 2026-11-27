use super::*;

pub(super) const THEME: &str = "rogue_2";
const KNIGHT: &str = "rogue_2_relic_grace_83";
const KNIGHT_LOST: &str = "rogue_2_relic_grace_84";
const RESEARCH: &str = "rogue_2_relic_curse_7";
const HEART: &str = "rogue_2_relic_curse_8";
const MEMORY: &str = "rogue_2_relic_curse_9";
const TREE: &str = "rogue_2_relic_curse_10";
const RESOLVE: [&str; 3] = [
    "rogue_2_relic_grace_88",
    "rogue_2_relic_grace_89",
    "rogue_2_relic_grace_90",
];
const ENDINGS: [&str; 4] = [
    "ro2_ending_1",
    "ro2_ending_2",
    "ro2_ending_3",
    "ro2_ending_4",
];
const HAS_KNIGHT_SCENE: &str = "scene_ro2_bossa2_enter";
const HEART_SCENE: &str = "scene_ro2_bossb2_enter";
const SONG_SCENE: &str = "scene_ro2_bossb3_enter";
const RITUAL_SCENE: &str = "scene_ro2_bossc2_enter";
const TRANSFORM_SCENE: &str = "scene_ro2_bossc3_enter";

pub(super) fn quest_relic(id: &str) -> bool {
    matches!(
        id,
        KNIGHT
            | KNIGHT_LOST
            | RESEARCH
            | HEART
            | MEMORY
            | TREE
            | "rogue_2_relic_grace_85"
            | "rogue_2_relic_grace_86"
            | "rogue_2_relic_grace_87"
    ) || RESOLVE.contains(&id)
}

pub(super) fn story_scene(id: &str) -> bool {
    id.starts_with("scene_ro2_boss")
}

pub(super) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let (family, options): (&str, &[u8]) = match scene {
        "scene_ro2_bossa1_enter" => ("bossa1", &[1, 2, 3]),
        "scene_ro2_bossa1_1" | "scene_ro2_bossa1_2" => ("bossa1", &[4]),
        "scene_ro2_bossa2_enter" => ("bossa2", &[1, 2, 3]),
        "scene_ro2_bossb1_enter" => ("bossb1", &[1, 2, 3]),
        "scene_ro2_bossb1_1" | "scene_ro2_bossb1_2" | "scene_ro2_bossb1_3" => ("bossb1", &[4]),
        HEART_SCENE => ("bossb2", &[1, 2, 3, 4, 5, 6]),
        SONG_SCENE => ("bossb3", &[1]),
        RITUAL_SCENE => ("bossc2", &[1, 2]),
        TRANSFORM_SCENE => ("bossc3", &[1, 2, 3]),
        "scene_ro2_teleport_enter" => ("teleport", &[1, 2]),
        "scene_ro2_teleport_1" => ("teleport", &[3]),
        "scene_ro2_teleport_2" => return Some(vec!["choice_leave".into()]),
        _ if story_scene(scene) => return Some(vec!["choice_leave".into()]),
        _ => return None,
    };
    Some(
        options
            .iter()
            .map(|n| format!("choice_ro2_{family}_{n}"))
            .collect(),
    )
}

pub(super) fn choice_available(current: &Value, player: &Value, choice: &str) -> Option<bool> {
    match choice {
        "choice_ro2_bossa1_1" => {
            let available = player["property"]["population"]["max"]
                .as_i64()
                .unwrap_or(0)
                .saturating_sub(
                    player["property"]["population"]["cost"]
                        .as_i64()
                        .unwrap_or(0),
                );
            return Some(available >= 2);
        }
        "choice_ro2_bossb2_6" => return Some(true),
        "choice_ro2_teleport_1" => {
            return Some(
                current["inventory"]["consumable"]["rogue_2_key"]
                    .as_i64()
                    .unwrap_or(0)
                    > 0,
            );
        }
        _ => {}
    }
    let minimum = match choice {
        "choice_ro2_bossb2_1"
        | "choice_ro2_bossb2_2"
        | "choice_ro2_bossb2_3"
        | "choice_ro2_bossb2_4"
        | "choice_ro2_bossb2_5" => 20,
        "choice_ro2_bossc3_1" => 90,
        "choice_ro2_bossc3_2" => 50,
        _ => return None,
    };
    Some(super::caerula_combat::light(current) >= minimum)
}

pub(super) fn choice_cost(current: &mut Value, player: &mut Value, choice: &str) -> bool {
    match choice {
        "choice_ro2_bossa1_1" => {
            let population = &mut player["property"]["population"]["max"];
            *population = json!(population.as_i64().unwrap_or(0) - 2);
        }
        "choice_ro2_bossb2_1"
        | "choice_ro2_bossb2_2"
        | "choice_ro2_bossb2_3"
        | "choice_ro2_bossb2_4"
        | "choice_ro2_bossb2_5" => {
            super::caerula_combat::add_light(current, -20);
        }
        "choice_ro2_bossb2_6" => {}
        "choice_ro2_teleport_1" => consumable_add(current, "rogue_2_key", -1),
        _ => return false,
    }
    true
}

fn knight_active(current: &Value) -> bool {
    blackstream::has_relic(current, KNIGHT) && !blackstream::has_relic(current, KNIGHT_LOST)
}

fn deeper_ending(current: &Value) -> Option<&'static str> {
    if RESOLVE.iter().any(|id| blackstream::has_relic(current, id)) {
        Some(ENDINGS[3])
    } else if blackstream::has_relic(current, HEART) {
        Some(ENDINGS[2])
    } else {
        None
    }
}

fn eligible_clear(state: &mut PlayerState, ending: &str) -> bool {
    let Some(record) = state.get(&["rlv2", "outer", THEME, "record"]) else {
        return false;
    };
    record["endingCnt"]["NORMAL"][ending]
        .as_i64()
        .is_some_and(|count| count > 0)
        || record["history"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                entry["mode"].as_str() == Some("NORMAL")
                    && entry["result"].as_i64() == Some(1)
                    && entry["ending"].as_str() == Some(ending)
            })
        || record["bandCnt"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(band, rows)| {
                rows[ending].as_i64().is_some_and(|count| count > 0)
                    && record["bandGrade"][band][ending]
                        .as_i64()
                        .is_some_and(|grade| grade >= 0)
            })
}

pub(super) fn prepare_floor(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    generated: &mut Value,
    zone: i64,
) -> Result<(), RuleError> {
    let zone_key = zone.to_string();
    let opening = zone == 3 && eligible_clear(state, ENDINGS[1]);
    let scenes: Vec<(&str, i64)> = match zone {
        3 => {
            let mut scenes = Vec::new();
            if eligible_clear(state, ENDINGS[0]) {
                scenes.push(("scene_ro2_bossa1_enter", if opening { 3 } else { 2 }));
            }
            if opening {
                scenes.push(("scene_ro2_bossb1_enter", 2));
            }
            scenes
        }
        4 if blackstream::has_relic(current, MEMORY) => {
            vec![(RITUAL_SCENE, 3), (TRANSFORM_SCENE, 2)]
        }
        4 if knight_active(current) => vec![(HAS_KNIGHT_SCENE, 2)],
        5 if blackstream::has_relic(current, MEMORY) && deeper_ending(current).is_none() => {
            vec![(TRANSFORM_SCENE, 2)]
        }
        5 if blackstream::has_relic(current, RESEARCH) => vec![(HEART_SCENE, 3), (SONG_SCENE, 2)],
        _ => Vec::new(),
    };
    let Some(nodes) = generated["zones"][&zone_key]["nodes"].as_object_mut() else {
        return Ok(());
    };
    let last_column = nodes
        .values()
        .filter_map(exploration::node_pos_x)
        .max()
        .unwrap_or(0);
    for (scene, from_tail) in scenes {
        if scrap::row(detail, "ChoiceScenes", scene).is_none() {
            continue;
        }
        let Some((index, node)) = nodes.iter_mut().find(|(_, node)| {
            node["pos"]["x"].as_i64() == Some(last_column - from_tail + 1)
                && node["pos"]["y"].as_i64() == Some(0)
        }) else {
            continue;
        };
        node["type"] = json!(32);
        node.as_object_mut().expect("map node").remove("stage");
        crate::ext::ext_set(
            state,
            &["rlv2", "run", "caerulaStory", &zone_key, index],
            json!(scene),
        )?;
    }
    if let Some(stage) = boss_stage(current, zone) {
        if scrap::row(detail, "Stages", stage).is_none() {
            return Err(RuleError::internal("水月与深蓝之树结局关卡缺失"));
        }
        for node in nodes
            .values_mut()
            .filter(|node| node["type"].as_i64() == Some(4))
        {
            node["stage"] = json!(stage);
        }
    }
    Ok(())
}

pub(super) fn take_scene(
    state: &mut PlayerState,
    current: &Value,
    zone: &str,
    node: &str,
) -> Result<Option<String>, RuleError> {
    let path = ["rlv2", "run", "caerulaStory", zone, node];
    let Some(scene) = crate::ext::ext_get(state, &path) else {
        return Ok(None);
    };
    crate::ext::ext_remove(state, &path)?;
    let Some(scene) = scene.as_str() else {
        return Ok(None);
    };
    let eligible = match scene {
        HAS_KNIGHT_SCENE => knight_active(current),
        HEART_SCENE => {
            super::caerula_combat::light(current) >= 20 && blackstream::has_relic(current, RESEARCH)
        }
        SONG_SCENE => blackstream::has_relic(current, HEART),
        RITUAL_SCENE => blackstream::has_relic(current, MEMORY),
        TRANSFORM_SCENE => {
            blackstream::has_relic(current, MEMORY) && deeper_ending(current).is_none()
        }
        _ => true,
    };
    Ok(eligible.then(|| scene.to_owned()))
}

pub(super) fn boss_stage(current: &Value, zone: i64) -> Option<&'static str> {
    match zone {
        5 => Some(if knight_active(current) {
            "ro2_b_5"
        } else {
            "ro2_b_4"
        }),
        6 => match deeper_ending(current) {
            Some("ro2_ending_4") => Some("ro2_b_7"),
            Some("ro2_ending_3") => Some("ro2_b_6"),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn stage_ending(current: &Value, zone: i64, stage: &str) -> Option<&'static str> {
    if boss_stage(current, zone) != Some(stage) || (zone == 5 && deeper_ending(current).is_some()) {
        return None;
    }
    match stage {
        "ro2_b_4" => Some(ENDINGS[0]),
        "ro2_b_5" => Some(ENDINGS[1]),
        "ro2_b_6" => Some(ENDINGS[2]),
        "ro2_b_7" => Some(ENDINGS[3]),
        _ => None,
    }
}

fn preview_ending(current: &Value, player: &mut Value) -> Option<Value> {
    let ending = deeper_ending(current).unwrap_or(ENDINGS[usize::from(knight_active(current))]);
    if player["toEnding"].as_str() == Some(ending) {
        return None;
    }
    player["toEnding"] = json!(ending);
    player["chgEnding"] = json!(true);
    Some(json!({"path":"rlv2ChangeEnding","payload":{}}))
}

pub(super) fn relic_effects(
    pkg: &Package,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    id: &str,
    now: i64,
) -> Vec<Value> {
    let mut pushes = Vec::new();
    if !quest_relic(id) {
        return pushes;
    }
    for buff in relic_buffs(pkg, THEME, id).into_iter().flatten() {
        match buff.key.as_str() {
            "immediate_reward" => {
                let count = buff.num("count").unwrap_or(0.0) as i64;
                match buff.text("id").as_deref() {
                    Some("rogue_2_gold") => add_property_i64(player, "gold", count),
                    Some("rogue_2_key") => consumable_add(current, "rogue_2_key", count),
                    _ => {}
                }
            }
            "immediate_cost" if buff.text("id").as_deref() == Some("rogue_2_san") => {
                super::caerula_combat::add_light(
                    current,
                    -(buff.num("count").unwrap_or(0.0) as i64),
                );
            }
            "immediate_mutation" => dice::grant_immediate_mutation(detail, current, now, id),
            "immediate_virtue" => {
                dice::grant_immediate_virtues(
                    detail,
                    current,
                    now,
                    id,
                    buff.num("count").unwrap_or(0.0) as usize,
                );
            }
            _ => {}
        }
    }
    if matches!(id, KNIGHT | KNIGHT_LOST | HEART) || RESOLVE.contains(&id) {
        pushes.extend(preview_ending(current, player));
    }
    pushes
}

pub(super) fn knight_lost(report: &Value) -> bool {
    report["battleData"]["stats"]["charStats"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|row| {
            row["Key"]["charId"].as_str() == Some("trap_079_allydonq")
                && (row["Key"]["counterType"].as_str() == Some("DEAD")
                    || row["Key"]["counterType"].as_i64() == Some(1))
                && row["Value"].as_i64().is_some_and(|count| count > 0)
        })
}

pub(super) fn after_battle(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    zone: i64,
    outcome: &BattleOutcome,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(Vec::new());
    };
    let mut change = 0;
    for (id, key) in [(RESEARCH, "battle_extra_reward"), (TREE, "gain_on_perfect")] {
        if !blackstream::has_relic(&current, id) || (id == TREE && outcome.complete_state != 3) {
            continue;
        }
        for buff in relic_buffs(pkg, THEME, id).into_iter().flatten() {
            if buff.key == key && buff.text("id").as_deref() == Some("rogue_2_san") {
                change += buff.num("count").unwrap_or(0.0) as i64;
            }
        }
    }
    if change != 0 {
        let before = super::caerula_commission::resource(player, &current);
        super::caerula_combat::add_light(&mut current, change);
        super::caerula_commission::resources(player, &current, before);
        state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    }
    if !(3..=4).contains(&zone) || !outcome.caerula_knight_lost || !knight_active(&current) {
        return Ok(Vec::new());
    }
    gain_exploration_relic(state, pkg, &mut current, THEME, KNIGHT_LOST, now)?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    Ok(preview_ending(&current, player).into_iter().collect())
}

pub(crate) fn record_clear(
    detail: &Record<'_>,
    outer: &mut Value,
    brief: &Value,
    now: i64,
) -> Result<(), RuleError> {
    let ending = brief["ending"]
        .as_str()
        .filter(|id| ENDINGS.contains(id))
        .ok_or_else(|| RuleError::internal("水月与深蓝之树结算缺少有效结局"))?;
    if scrap::row(detail, "Endings", ending).is_none() {
        return Err(RuleError::internal("水月与深蓝之树结局不在内容包中"));
    }
    let mode = brief["mode"].as_str().unwrap_or_default();
    let grade = brief["modeGrade"].as_i64().unwrap_or(0);
    let count = &mut outer["record"]["endingCnt"][mode][ending];
    *count = json!(count.as_i64().unwrap_or(0).saturating_add(1));
    if mode == "NORMAL" {
        if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
            let band = scrap::row(detail, "BandRef", band)
                .and_then(|row| row.str("NormalBandId").map(str::to_owned))
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| band.to_owned());
            let count = &mut outer["record"]["bandCnt"][&band][ending];
            *count = json!(count.as_i64().unwrap_or(0).saturating_add(1));
            let best = &mut outer["record"]["bandGrade"][&band][ending];
            *best = json!(best.as_i64().unwrap_or(grade).max(grade));
        }
    }
    let books = detail
        .table("ArchiveComp")
        .and_then(|row| row.table("Endbook"))
        .and_then(|row| row.list("Endbook"));
    let Some(books) = books else {
        return Ok(());
    };
    let Some(book) = (0..books.len())
        .filter_map(|i| books.table(i)?.table("Value"))
        .find(|book| book.str("EndingId") == Some(ending))
    else {
        return Ok(());
    };
    if let Some(cg) = book.str("CgId").filter(|id| !id.is_empty()) {
        let row = &mut outer["collect"]["pic"][cg];
        *row = json!(row.as_i64().unwrap_or(0).max(1));
    }
    let clears = outer["record"]["endingCnt"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, counts)| counts[ending].as_i64())
        .fold(0_i64, i64::saturating_add);
    if let Some(items) = book.list("ClientEndbookItemDatas") {
        for item in (0..items.len()).filter_map(|i| items.table(i)) {
            let enrolled = item
                .str("EnrollId")
                .filter(|id| !id.is_empty())
                .is_none_or(|id| {
                    scrap::row(detail, "Enrolls", id)
                        .and_then(|row| row.i64("EnrollTime"))
                        .is_some_and(|start| now >= start)
                });
            if item.i64("SortId") != Some(2) || !enrolled {
                continue;
            }
            if let Some(id) = item.str("EndBookId") {
                let row = &mut outer["collect"]["endBook"][id];
                if row["state"].as_i64() != Some(2) {
                    *row = if clears >= 3 {
                        json!({"state": 1, "progress": null})
                    } else {
                        json!({"state": 0, "progress": [clears]})
                    };
                }
            }
        }
    }
    Ok(())
}
