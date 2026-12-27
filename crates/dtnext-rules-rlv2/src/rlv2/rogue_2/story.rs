use dtnext_rules_core::prelude::*;
use super::super::*;

pub(in crate::rlv2) const THEME: &str = "rogue_2";
const KNIGHT: &str = "rogue_2_relic_grace_83";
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

fn defeated_knight_relic<'a>(detail: &Record<'a>) -> Option<&'a str> {
    let id = detail.table("GameConst")?.nonempty_str("TrapRewardRelicId")?;
    detail.dict_record("Relics", id)?;
    Some(id)
}

pub(in crate::rlv2) fn quest_relic(detail: &Record<'_>, id: &str) -> bool {
    matches!(
        id,
        KNIGHT
            | RESEARCH
            | HEART
            | MEMORY
            | TREE
            | "rogue_2_relic_grace_85"
            | "rogue_2_relic_grace_86"
            | "rogue_2_relic_grace_87"
    ) || RESOLVE.contains(&id) || defeated_knight_relic(detail) == Some(id)
}

pub(in crate::rlv2) fn story_scene(id: &str) -> bool {
    id.starts_with("scene_ro2_boss")
}

pub(in crate::rlv2) fn hidden_zone_completed(current: &Value) -> bool {
    current["map"]["zones"]["7"]["nodes"].object_values().any(|node| {
        node["zone_end"] == true && node.field_i64("fts").is_some_and(|ts| ts > 0)
    })
}

pub(in crate::rlv2) fn scene_options(menus: crate::rlv2::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_ro2_")?.rsplit_once('_')?;
    if !story_scene(scene) && family != "teleport" {
        return None;
    }
    detail.dict_record("ChoiceScenes", scene)?;
    menus.get(scene).or_else(||
        (story_scene(scene) || step == "2").then(|| vec!["choice_leave".into()]))
}

pub(in crate::rlv2) fn choice_available(current: &Value, player: &Value, choice: &str) -> Option<bool> {
    match choice {
        "choice_ro2_bossa1_1" => {
            let available = player["property"]["population"]["max"].i64_or_zero()
                .saturating_sub(
                    player["property"]["population"]["cost"].i64_or_zero(),
                );
            return Some(available >= 2);
        }
        "choice_ro2_bossb2_6" => return Some(true),
        "choice_ro2_teleport_1" => {
            return Some(
                current["inventory"]["consumable"]["rogue_2_key"].i64_or_zero()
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
    Some(super::super::rogue_2_combat::light(current) >= minimum)
}

pub(in crate::rlv2) fn choice_cost(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
) -> RuleResult<bool> {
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
            super::super::rogue_2_combat::add_light(current, -20);
        }
        "choice_ro2_bossb2_6" => {}
        "choice_ro2_teleport_1" => {
            let key = "rogue_2_key";
            let before = current["inventory"]["consumable"][key].i64_or_zero().max(0);
            consumable_add(current, key, -1);
            // 两次选择分别下发旧图删除和新图，避免同一 delta 内节点和子字段的删除路径冲突。
            if hidden_zone_completed(current) {
                current["map"]["zones"].as_object_mut().expect("completed hidden zone").remove("7");
                state.remove_value_with_delta(&["rlv2", "current", "map", "zones", "7"])?;
            }
            let paid = before.saturating_sub(current["inventory"]["consumable"][key].i64_or_zero().max(0));
            super::super::monthly::note_item_use(state, pkg, &current["game"], "KEY_POINT", paid)?;
            super::super::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "KEY_POINT", paid);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn knight_active(detail: &Record<'_>, current: &Value) -> bool {
    has_relic(current, KNIGHT)
        && !defeated_knight_relic(detail).is_some_and(|id| has_relic(current, id))
}

fn deeper_ending(current: &Value) -> Option<&'static str> {
    if RESOLVE.iter().any(|id| has_relic(current, id)) {
        Some(ENDINGS[3])
    } else if has_relic(current, HEART) {
        Some(ENDINGS[2])
    } else {
        None
    }
}

fn eligible_clear(state: &mut PlayerState, ending: &str) -> bool {
    let record = some_or!(state.get(&["rlv2", "outer", THEME, "record"]), return false);
    record_has_clear(&record, ending)
}

pub(super) fn any_clear(record: &Value) -> bool {
    ENDINGS.into_iter().any(|ending| record_has_clear(record, ending))
}

pub(in crate::rlv2) fn record_has_clear(record: &Value, ending: &str) -> bool {
    record["endingCnt"]["NORMAL"][ending]
        .as_i64()
        .is_some_and(|count| count > 0)
        || record["history"].array_items()
            .any(|entry| {
                entry["mode"].as_str() == Some("NORMAL")
                    && entry["result"].as_i64() == Some(1)
                    && entry["ending"].as_str() == Some(ending)
            })
        || record["bandCnt"].object_entries()
            .any(|(band, rows)| {
                rows[ending].as_i64().is_some_and(|count| count > 0)
                    && record["bandGrade"][band][ending]
                        .as_i64()
                        .is_some_and(|grade| grade >= 0)
            })
}

pub(in crate::rlv2) fn prepare_floor(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    generated: &mut Value,
    zone: i64,
) -> RuleResult {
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
        4 if has_relic(current, MEMORY) => {
            vec![(RITUAL_SCENE, 3), (TRANSFORM_SCENE, 2)]
        }
        4 if knight_active(detail, current) => vec![(HAS_KNIGHT_SCENE, 2)],
        5 if has_relic(current, MEMORY) && deeper_ending(current).is_none() => {
            vec![(TRANSFORM_SCENE, 2)]
        }
        5 if has_relic(current, RESEARCH) => vec![(HEART_SCENE, 3), (SONG_SCENE, 2)],
        _ => Vec::new(),
    };
    let nodes = some_or!(generated["zones"][&zone_key]["nodes"].as_object_mut(), return Ok(()));
    let last_column = nodes
        .values()
        .filter_map(exploration::node_pos_x)
        .max()
        .unwrap_or(0);
    for (scene, from_tail) in scenes {
        if detail.dict_record("ChoiceScenes", scene).is_none() {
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
    let stage = if zone == 3 {
        let mut pool = map::middle_bosses(detail, THEME, true);
        RuleError::internal_if(pool.is_empty(), "水月与深蓝之树第三层险路恶敌关卡缺失")?;
        let mut rng = SeededRng::new(random::keyed(state, current, THEME, "middle-boss"));
        Some(pool.swap_remove(rng_below(&mut rng, pool.len())))
    } else if let Some(stage) = boss_stage(detail, current, zone) {
        RuleError::internal_if(detail.dict_record("Stages", stage).is_none(), "水月与深蓝之树结局关卡缺失")?;
        Some(stage.to_owned())
    } else {
        None
    };
    if let Some(stage) = stage {
        for node in nodes
            .values_mut()
            .filter(|node| node["type"].as_i64() == Some(4))
        {
            node["stage"] = json!(stage);
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn take_scene(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    zone: &str,
    node: &str,
) -> RuleResult<Option<String>> {
    let path = ["rlv2", "run", "caerulaStory", zone, node];
    let scene = some_or!(crate::ext::ext_get(state, &path), return Ok(None));
    crate::ext::ext_remove(state, &path)?;
    let scene = some_or!(scene.as_str(), return Ok(None));
    let eligible = match scene {
        HAS_KNIGHT_SCENE => knight_active(detail, current),
        HEART_SCENE => {
            super::super::rogue_2_combat::light(current) >= 20 && has_relic(current, RESEARCH)
        }
        SONG_SCENE => has_relic(current, HEART),
        RITUAL_SCENE => has_relic(current, MEMORY),
        TRANSFORM_SCENE => {
            has_relic(current, MEMORY) && deeper_ending(current).is_none()
        }
        _ => true,
    };
    Ok(eligible.then(|| scene.to_owned()))
}

pub(in crate::rlv2) fn boss_stage(detail: &Record<'_>, current: &Value, zone: i64) -> Option<&'static str> {
    match zone {
        5 => Some(if knight_active(detail, current) {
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

pub(crate) fn stage_ending(detail: &Record<'_>, current: &Value, zone: i64, stage: &str) -> Option<&'static str> {
    if boss_stage(detail, current, zone) != Some(stage) || (zone == 5 && deeper_ending(current).is_some()) {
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

fn preview_ending(detail: &Record<'_>, current: &Value, player: &mut Value) -> Option<Value> {
    let ending = deeper_ending(current).unwrap_or(ENDINGS[usize::from(knight_active(detail, current))]);
    if player["toEnding"].as_str() == Some(ending) {
        return None;
    }
    player["toEnding"] = json!(ending);
    player["chgEnding"] = json!(true);
    Some(push::change_ending())
}

pub(in crate::rlv2) fn relic_ending_preview(
    detail: &Record<'_>, current: &Value, player: &mut Value, id: &str,
) -> Vec<Value> {
    if matches!(id, KNIGHT | HEART) || RESOLVE.contains(&id) || defeated_knight_relic(detail) == Some(id) {
        preview_ending(detail, current, player).into_iter().collect()
    } else {
        Vec::new()
    }
}

pub(in crate::rlv2) fn knight_lost(pkg: &Package, report: &Value) -> bool {
    let Some(trap) = pkg.rogue_detail(THEME).and_then(|detail| detail.table("GameConst"))
        .and_then(|constants| constants.nonempty_str("SpecialTrapId"))
    else { return false; };
    report["battleData"]["stats"]["charStats"].array_items()
        .any(|row| {
            let key = &row["Key"];
            (key["counterType"].as_str() == Some("DEAD") || key["counterType"].as_i64() == Some(1))
                && row["Value"].as_i64().is_some_and(|count| count > 0)
                && key["charId"].as_str() == Some(trap)
        })
}

pub(in crate::rlv2) fn after_battle(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    player: &mut Value,
    zone: i64,
    outcome: &BattleOutcome,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(Vec::new()));
    if !(3..=4).contains(&zone) || !outcome.rogue_2().is_some_and(|f| f.knight_lost) {
        return Ok(Vec::new());
    }
    let Some(detail) = pkg.rogue_detail(THEME) else { return Ok(Vec::new()); };
    let Some(reward) = defeated_knight_relic(&detail) else { return Ok(Vec::new()); };
    if !knight_active(&detail, &current) {
        return Ok(Vec::new());
    }
    gain_exploration_relic(state, pkg, &mut current, THEME, reward, now)?;
    state.save_part("inventory", &current["inventory"])?;
    Ok(preview_ending(&detail, &current, player).into_iter().collect())
}

const RUBBLE_LEFT: u8 = 1;
const NO_CONFLICT_DEPARTURE: u8 = 2;
const NO_EXIT: u8 = 4;
const NO_LEVITATION_BREAK: u8 = 8;
const ENDBOOK_BATTLE: &[&str] = &["rlv2", "run", "endingArchive"];

fn simple_event(info: &Value, key: &str) -> Option<bool> {
    if let Some(entries) = info.as_object() {
        return entries.get(key).map_or(Some(false), |count| {
            count
                .as_i64()
                .filter(|count| *count >= 0)
                .map(|count| count > 0)
        });
    }
    let mut found = false;
    for entry in info.as_array()?.iter().filter(|entry| entry["Key"] == key) {
        let count = entry["Value"].as_i64().filter(|count| *count >= 0)?;
        found |= count > 0;
    }
    Some(found)
}

pub(in crate::rlv2) fn endbook_battle_facts(report: &Value) -> u8 {
    let stats = &report["battleData"]["stats"];
    let mut facts = 0;
    // 2.7.91 buff_template_holder: enemy_sygirl_fly 在仍存活且未重生时记录 fell，
    // enemy_syskad_log_extra 在「斗争之面容」监听干员退场并记录 withdraw。
    let extra = &stats["extraBattleInfo"];
    if simple_event(extra, "SIMPLE,enemy_2037_sygirl,fell") == Some(false) {
        facts |= NO_LEVITATION_BREAK;
    }
    if simple_event(extra, "SIMPLE,enemy_2039_syskad,withdraw") == Some(false) {
        facts |= NO_CONFLICT_DEPARTURE;
    }
    if let Some(chars) = stats["charStats"].as_array() {
        let mut rubble_destroyed = 0_i64;
        for row in chars {
            let id = some_or!(row["Key"]["charId"].as_str(), continue);
            let count = row["Value"].i64_or_zero().max(0);
            let kind = &row["Key"]["counterType"];
            let died = kind == "DEAD" || kind == 1;
            if died && id == "trap_027_stone" {
                rubble_destroyed = rubble_destroyed.saturating_add(count);
            }
        }
        // ro2_b_5 的 Predefines 固定部署三块 trap_027_stone。
        if rubble_destroyed < 3 {
            facts |= RUBBLE_LEFT;
        }
    }
    if let Some(enemies) = stats["enemyStats"].as_array() {
        let unit_arrived = enemies.iter().any(|row| {
            let kind = &row["Key"]["counterType"];
            row["Value"].i64_or_zero() > 0
                && (kind == "REACH_EXIT" || kind == "DEADLIKE_REACH_EXIT" || kind == 2 || kind == 4)
        });
        if !unit_arrived {
            facts |= NO_EXIT;
        }
    }
    facts
}

pub(in crate::rlv2) fn record_endbook_battle(
    state: &mut PlayerState,
    stage: &str,
    ending: &str,
    facts: u8,
) -> RuleResult {
    let required = match (stage, ending) {
        ("ro2_b_4", "ro2_ending_1") => NO_LEVITATION_BREAK,
        ("ro2_b_5", "ro2_ending_2") => RUBBLE_LEFT,
        ("ro2_b_6", "ro2_ending_3") => NO_CONFLICT_DEPARTURE,
        ("ro2_b_7", "ro2_ending_4") => NO_EXIT,
        _ => return Ok(()),
    };
    if facts & required != 0 {
        crate::ext::ext_set(state, ENDBOOK_BATTLE, json!(ending))?;
    }
    Ok(())
}

pub(crate) fn record_clear(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    outer: &mut Value,
    brief: &Value,
    now: i64,
) -> RuleResult {
    let ending = brief["ending"]
        .as_str().filter(|id| ENDINGS.contains(id)).or_internal("水月与深蓝之树结算缺少有效结局")?;
    RuleError::internal_if(detail.dict_record("Endings", ending).is_none(), "水月与深蓝之树结局不在内容包中")?;
    let mode = brief["mode"].str_or_empty();
    let grade = brief["modeGrade"].i64_or_zero();
    common::increment(&mut outer["record"]["endingCnt"][mode][ending], 1);
    if mode == "NORMAL" {
        if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
            let band = content::normal_band_id(detail, band);
            common::record_band(outer, band, ending, grade, grade);
        }
    }
    endbook::project_ending_picture(pkg, detail, THEME, outer, ending, now);
    let books = some_or!(super::archive::archive_rows(detail, "Endbook"), return Ok(()));
    let Some(book) = books.records()
        .filter_map(|row| row.table("Value"))
        .find(|book| book.str("EndingId") == Some(ending))
    else {
        return Ok(());
    };
    let clears = outer["record"]["endingCnt"].object_entries()
        .filter_map(|(_, counts)| counts[ending].as_i64())
        .fold(0_i64, i64::saturating_add);
    let battle_condition = crate::ext::ext_get(state, ENDBOOK_BATTLE)
        .is_some_and(|value| value.as_str() == Some(ending));
    for item in book.records("ClientEndbookItemDatas") {
        let id = some_or!(item.str("EndBookId"), continue);
        if !endbook::released(pkg, detail, "ENDBOOK", id, item.str("EnrollId"), now)
            || outer["collect"]["endBook"][id]["state"].i64_or_zero() >= 1
        {
            continue;
        }
        outer["collect"]["endBook"][id] = match item.i64("SortId") {
            Some(1) => json!({"state": 1, "progress": null}),
            Some(2) => endbook::repeated_ending_progress(clears),
            Some(3) if battle_condition => json!({"state": 1, "progress": null}),
            _ => continue,
        };
    }
    Ok(())
}
