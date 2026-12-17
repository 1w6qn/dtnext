//! 黑流树海结局：资格、剧情节点、关卡事实和奖励。
use crate::rlv2::push;
use super::super::{blackstream_mechanics::has_relic, *};

#[derive(Debug, Clone, Default)]
pub struct ExplorerBattleFacts {
    first_death: Option<(String, String)>,
    second_death: bool,
    excavated: bool,
}

mod battle;
pub(in crate::rlv2) use battle::{after_battle, battle_facts, battle_runes, extra_battle_reward};

const THEME: &str = "rogue_6";
pub(in crate::rlv2) const BEACON: &str = "rogue_6_relic_final_3";
pub(in crate::rlv2) const PILGRIMAGE: &str = "rogue_6_relic_final_7";
pub(in crate::rlv2) const PACT: &str = "rogue_6_relic_final_8";
pub(in crate::rlv2) const OMEN: &str = "rogue_6_relic_final_9";
pub(in crate::rlv2) const BLUEPRINT: &str = "rogue_6_relic_final_10";
const EXPLORER: &[&str] = &["rlv2", "run", "sunsetExplorer"];
const INFORMANT: &[&str] = &["rlv2", "run", "informantResolved"];
const RESCUE_SEEN: &[&str] = &["rlv2", "run", "sunsetRescueSeen"];
const INCIDENT: i64 = 32;
const NORMAL_BATTLE: i64 = 1;
const AUTOPSY: &str = "ro6_t_12";
const ASH_PIT: &str = "ro6_s_1";
const ISLANDS: &[&str] = &["rlv2", "run", "sunsetNodes"];
const WEAKENINGS: &[&str] = &["rlv2", "run", "tuningRitual"];

const BATTLE: &[&str] = &["rlv2", "run", "gridStoryBattle"];

pub(in crate::rlv2) fn battle_event(state: &mut PlayerState) -> Option<String> {
    crate::ext::ext_get(state, BATTLE)?
        .as_str()
        .map(str::to_owned)
}

pub(in crate::rlv2) fn base_routes_unlocked(state: &mut PlayerState, current: &Value) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::super::blackstream_progress::has_clear(state, "NORMAL", "ro6_ending_1")
}

fn pilgrimage_unlocked(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> bool {
    let Some(start) = scrap::row(detail, "Enrolls", "rogue_6_enroll_1")
        .and_then(|row| row.i64("EnrollTime"))
        .filter(|start| *start <= now)
    else {
        return false;
    };
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::super::blackstream_progress::has_clear_since(state, start)
}

pub(in crate::rlv2) fn show_choice(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
    now: i64,
) -> bool {
    match choice {
        "choice_ro6_normal2_1" => scrap::has_instance(current, "rogue_6_scrap_G_12"),
        "choice_ro6_normal5_3" => has_relic(current, super::super::blackstream_relics::SOURCE_KEY),
        "choice_ro6_final1_8" | "choice_ro6_final1_10" => {
            matches!(
                current["player"]["cursor"]["zone"].as_i64(),
                Some(1000 | 1001)
            ) && !has_relic(current, PILGRIMAGE)
                && pilgrimage_unlocked(state, detail, current, now)
        }
        "choice_ro6_scout_3" => {
            matches!(
                current["player"]["cursor"]["zone"].as_i64(),
                Some(1001..=1003)
            ) && !has_relic(current, BEACON)
                && base_routes_unlocked(state, current)
        }
        "choice_ro6_end2_5" => has_relic(current, PACT),
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has_relic(current, "rogue_6_relic_legacy_113")
        }
        "choice_ro6_end1_1" => !current["map"]["zones"]["1004"]["nodes"]
            .as_object()
            .into_iter()
            .flat_map(|nodes| nodes.values())
            .any(|node| {
                node["attach"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|id| id.as_str() == Some("rogue_6_bubble_03"))
            }),
        _ => true,
    }
}

pub(in crate::rlv2) fn filter_options(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    scene: &mut Value,
    now: i64,
) {
    let hidden: Vec<_> = scene["choices"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.keys())
        .filter(|id| !show_choice(state, detail, current, id, now))
        .cloned()
        .collect();
    for id in hidden {
        if let Some(choices) = scene["choices"].as_object_mut() {
            choices.remove(&id);
        }
        if let Some(data) = scene["choiceAdditional"].as_object_mut() {
            data.remove(&id);
        }
    }
    if scene["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("scene_ro6_sacrifice"))
    {
        let marked = cursor_node_with_index(current).is_some_and(|(_, _, _, _, _, node)| {
            node["attach"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_str() == Some("rogue_6_bubble_06"))
            })
        });
        if marked
            && !has_relic(current, "rogue_6_relic_final_6")
            && scene["id"]
                .as_str()
                .is_some_and(|id| id.ends_with("_enter"))
        {
            let count = current["module"]["scrap"]["inventory"]
                .as_object()
                .into_iter()
                .flat_map(|items| items.values())
                .filter(|item| {
                    item["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("rogue_6_scrap_G_"))
                })
                .count();
            scene["choices"]["choice_ro6_sacrifice2_20"] = json!(i64::from(count >= 2));
            scene["choiceAdditional"]["choice_ro6_sacrifice2_20"] = json!({"rewards":[]});
        }
    }
    configure_wish(state, detail, current, scene, now);
    if matches!(scene["id"].as_str(), Some("scene_ro6_end4_enter"))
        && !explorer_available(state, current)
    {
        scene["choices"]["choice_ro6_end4_1"] = json!(0);
    }
}

fn configure_wish(state: &mut PlayerState, detail: &Record<'_>, current: &Value, scene: &mut Value, now: i64) {
    let Some(stage) = scene["id"].as_str() else { return };
    let options: &[&str] = match stage {
        "scene_ro6_wish_enter" => &["1", "2", "6"],
        "scene_ro6_wish_2" => &["4", "5", "7"],
        "scene_ro6_wish_3" => &["9", "10", "11"],
        _ => return,
    };
    let code = if stage == "scene_ro6_wish_enter" { "node_wish_relic" } else { "node_wish_relic_advanced" };
    let salt = format!("wish|{stage}|{}", current["player"]["cursor"]);
    let picked = super::super::blackstream_relics::draw(state, detail, current, code, now, &salt, options.len());
    for (i, suffix) in options.iter().enumerate() {
        let choice = format!("choice_ro6_wish_{suffix}");
        if scene["choices"][&choice].as_i64() != Some(1) { continue; }
        let item = picked.get(i).cloned().or_else(|| super::super::blackstream_relics::fallback(current));
        if let Some(id) = item {
            scene["choiceAdditional"][choice] = json!({"rewards":[{"id":id,"type":"ITEM","count":1}]});
        }
    }
}

pub(crate) fn stage_ending(stage: &str, zone: i64, current: &Value) -> Option<&'static str> {
    match (zone, stage) {
        (1004, "ro6_b_4" | "ro6_b_4_b") if !continues(current) => Some("ro6_ending_1"),
        (1004, "ro6_b_5" | "ro6_b_5_b") if !continues(current) => Some("ro6_ending_2"),
        (1005, "ro6_b_6") if has_relic(current, BEACON) && !has_relic(current, PACT) => {
            Some("ro6_ending_3")
        }
        (1005, "ro6_b_7" | "ro6_b_7_b") if has_relic(current, PACT) => Some("ro6_ending_4"),
        _ => None,
    }
}

pub(in crate::rlv2) fn continues(current: &Value) -> bool {
    has_relic(current, BEACON) || has_relic(current, PACT)
}

pub(in crate::rlv2) fn notify_ending(player: &mut Value, ending: &str) -> Option<Value> {
    if player["toEnding"].as_str() == Some(ending) {
        return None;
    }
    player["toEnding"] = json!(ending);
    player["chgEnding"] = json!(true);
    Some(push::change_ending())
}

fn explorer_available(state: &mut PlayerState, current: &Value) -> bool {
    if has_relic(current, PACT) {
        return false;
    }
    match crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0) {
        0 => true,
        1 => has_relic(current, OMEN),
        _ => false,
    }
}

pub(in crate::rlv2) fn register_island(
    state: &mut PlayerState,
    zone: &str,
    nodes: &[String],
) -> Result<(), RuleError> {
    crate::ext::ext_set(state, &[ISLANDS, &[zone]].concat(), json!(nodes))?;
    Ok(())
}

pub(in crate::rlv2) fn is_island(state: &mut PlayerState, zone: &str, node: &str) -> bool {
    crate::ext::ext_get(state, &[ISLANDS, &[zone]].concat()).is_some_and(|nodes| {
        nodes
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry.as_str() == Some(node))
    })
}

pub(in crate::rlv2) fn stage_scene(
    state: &mut PlayerState,
    current: &Value,
    node: &Value,
    kind: i64,
) -> Option<&'static str> {
    if kind != INCIDENT {
        return None;
    }
    let marked = node["attach"].as_array();
    if marked
        .into_iter()
        .flatten()
        .any(|id| id.as_str() == Some("rogue_6_bubble_02"))
    {
        return Some("scene_ro6_bomb1_enter");
    }
    if marked
        .into_iter()
        .flatten()
        .any(|id| id.as_str() == Some("rogue_6_bubble_05"))
    {
        return Some("scene_ro6_chimera2_enter");
    }
    if marked.is_some() {
        return None;
    }
    if crate::ext::ext_get_i64(state, EXPLORER) == Some(1)
        && crate::ext::ext_get_i64(state, RESCUE_SEEN).is_none()
        && !has_relic(current, OMEN)
        && !has_relic(current, PACT)
    {
        return Some("scene_ro6_revive_enter");
    }
    if has_relic(current, PILGRIMAGE)
        && !has_relic(current, BLUEPRINT)
        && node["fts"].is_null()
        && matches!(
            current["player"]["cursor"]["zone"].as_i64(),
            Some(1002..=1005)
        )
        && rng_below(
            &mut SeededRng::new(seed(
                0,
                THEME,
                &format!(
                    "blueprint|{}|{}|{}",
                    current["game"]["start"], current["player"]["cursor"]["zone"], node["index"]
                ),
            )),
            4,
        ) == 0
    {
        return Some("scene_ro6_end5_enter");
    }
    None
}

pub(in crate::rlv2) fn prepare_clues(
    state: &mut PlayerState,
    current: &Value,
    nodes: &mut Map<String, Value>,
    floor: i64,
    map_seed: u64,
    pushes: &mut Vec<Value>,
) {
    let mut rng = SeededRng::new(map_seed ^ 0x616d_6f72_7068);
    let choose = |rng: &mut SeededRng, nodes: &Map<String, Value>, kind| {
        let candidates: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| {
                node["type"].as_i64() == Some(kind)
                    && node["attach"].is_null()
                    && !node["stage"]
                        .as_str()
                        .is_some_and(|stage| stage.ends_with("_dlc1"))
            })
            .map(|(id, _)| id.clone())
            .collect();
        candidates.get(rng_below(rng, candidates.len())).cloned()
    };
    if (2..=4).contains(&floor)
        && base_routes_unlocked(state, current)
        && !has_relic(current, super::super::blackstream_effects::SANDBOX_ALPHA)
        && crate::ext::ext_get_i64(state, INFORMANT).is_none()
    {
        if let Some(id) = choose(&mut rng, nodes, INCIDENT) {
            let marker = "rogue_6_bubble_02";
            super::super::blackstream_mechanics::attach(&mut nodes[&id], marker);
            pushes.push(push::buoy_appeared(marker));
        }
    }
    if (3..=5).contains(&floor) && has_relic(current, BEACON) {
        for (kind, relic, marker, stage) in [
            (INCIDENT, "rogue_6_relic_final_4", "rogue_6_bubble_05", None),
            (
                NORMAL_BATTLE,
                "rogue_6_relic_final_5",
                "rogue_6_bubble_04",
                Some(AUTOPSY),
            ),
            (
                EV_SACRIFICE,
                "rogue_6_relic_final_6",
                "rogue_6_bubble_06",
                None,
            ),
        ] {
            if !has_relic(current, relic) {
                if let Some(id) = choose(&mut rng, nodes, kind) {
                    let node = &mut nodes[&id];
                    super::super::blackstream_mechanics::attach(node, marker);
                    pushes.push(push::buoy_appeared(marker));
                    if let Some(stage) = stage {
                        node["stage"] = json!(stage);
                    }
                }
            }
        }
    }
}

fn ritual_cost(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro6_end3_3" => Some("rogue_6_relic_final_4"),
        "choice_ro6_end3_6" => Some("rogue_6_relic_final_6"),
        "choice_ro6_end3_9" => Some("rogue_6_relic_final_5"),
        "choice_ro6_end3_4" | "choice_ro6_end3_7" | "choice_ro6_end3_10" => {
            Some("rogue_6_relic_cargo_13")
        }
        _ => None,
    }
}

pub(in crate::rlv2) fn allowed(current: &Value, choice: &str) -> bool {
    let has = |id| has_relic(current, id);
    match choice {
        "choice_ro6_end1_1" => {
            current
                .pointer("/player/property/gold")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                >= 50
        }
        "choice_ro6_end2_5" => has(PACT),
        "choice_ro6_final1_8" | "choice_ro6_final1_10" => {
            current["player"]["property"]["gold"].as_i64().unwrap_or(0) >= 10
        }
        "choice_ro6_revive_1" => {
            current["player"]["property"]["hp"]["max"]
                .as_i64()
                .unwrap_or(0)
                >= 2
        }
        "choice_ro6_scout_1" | "choice_ro6_scout_3" => {
            current["troop"]["expedition"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && current["troop"]["chars"].as_object().is_some_and(|chars| {
                    chars
                        .values()
                        .any(|ch| ch["type"].as_str() != Some(super::super::mercenary::STATE))
                })
        }
        "choice_ro6_wish_3" | "choice_ro6_wish_8" => {
            current
                .pointer("/player/property/gold")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                >= 4
        }
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has("rogue_6_relic_legacy_113")
        }
        _ => ritual_cost(choice).is_none_or(has),
    }
}

pub(in crate::rlv2) fn scene_options(scene: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match scene {
        "scene_ro6_end1_enter" => ("end1", &[1, 2]),
        "scene_ro6_end2_enter" => ("end2", &[1, 2, 5]),
        "scene_ro6_end2_2" => ("end2", &[3]),
        "scene_ro6_end2_3" => ("end2", &[6]),
        "scene_ro6_end3_enter" => ("end3", &[1, 2]),
        "scene_ro6_end3_1" => ("end3", &[3, 4, 5]),
        "scene_ro6_end3_3" => ("end3", &[6, 7, 8]),
        "scene_ro6_end3_4" => ("end3", &[9, 10, 11]),
        "scene_ro6_end4_enter" => ("end4", &[1, 2]),
        "scene_ro6_end4_1" => ("end4", &[3]),
        "scene_ro6_end5_enter" => ("end5", &[1, 3, 5]),
        "scene_ro6_end5_1" => ("end5", &[2]),
        "scene_ro6_end5_2" => ("end5", &[4]),
        "scene_ro6_revive_enter" => ("revive", &[1, 3]),
        "scene_ro6_revive_1" => ("revive", &[2]),
        "scene_ro6_chimera2_enter" => ("chimera2", &[1, 2]),
        "scene_ro6_sacrifice2_20" => ("sacrifice2", &[21]),
        "scene_ro6_bomb1_enter" => ("bomb1", &[1, 2, 3]),
        "scene_ro6_wish_enter" => ("wish", &[1, 2, 3, 6]),
        "scene_ro6_wish_2" => ("wish", &[4, 5, 7]),
        "scene_ro6_wish_3" => ("wish", &[9, 10, 11]),
        _ => return None,
    })
}

pub(in crate::rlv2) fn queue_battle(
    state: &mut PlayerState,
    current: &mut Value,
    detail: &Record<'_>,
    stage: &str,
    seq: i64,
) -> Result<Value, RuleError> {
    if scrap::row(detail, "Stages", stage).is_none() {
        return Err(RuleError::internal("命运节点关卡不在内容包中"));
    }
    let (zone, node, ..) =
        cursor_node_with_index(current).ok_or_else(|| RuleError::internal("命运节点位置缺失"))?;
    let map_node = &mut current["map"]["zones"][&zone]["nodes"][&node];
    map_node["stage"] = json!(stage);
    map_node["visibility"] = json!(0);
    if matches!(stage, "ro6_b_5" | "ro6_b_5_b") {
        map_node["type"] = json!(4);
        map_node["zone_end"] = json!(true);
    }
    let index = format!("e_{seq}");
    crate::ext::ext_set(state, BATTLE, json!(index))?;
    set_event_seq(state, seq + 1)?;
    Ok(json!({"index":index,"type":"BATTLE","content":{"battle":{"state":0}}}))
}

pub(in crate::rlv2) struct StoryChange {
    pub(in crate::rlv2) events: Vec<Value>,
    pub(in crate::rlv2) pushes: Vec<Value>,
    pub(in crate::rlv2) map_changed: bool,
}

pub(in crate::rlv2) fn handles(choice: &str) -> bool {
    [
        "choice_ro6_end1_",
        "choice_ro6_end2_",
        "choice_ro6_end3_",
        "choice_ro6_end4_",
        "choice_ro6_bomb1_",
        "choice_ro6_end5_",
        "choice_ro6_chimera2_",
        "choice_ro6_revive_",
        "choice_ro6_wish_",
    ]
    .iter()
    .any(|prefix| choice.starts_with(prefix))
        || matches!(
            choice,
            "choice_ro6_sacrifice2_20" | "choice_ro6_sacrifice2_21" | "choice_ro6_scout_4"
        )
}

pub(in crate::rlv2) fn resolve(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    choice: &str,
    next: &str,
    reward: &str,
    preview: Option<&str>,
) -> Result<StoryChange, RuleError> {
    if !allowed(current, choice) {
        return Err(RuleError::bad_request("不满足命运节点的选项条件"));
    }
    let mut out = StoryChange {
        events: Vec::new(),
        pushes: Vec::new(),
        map_changed: false,
    };
    if let Some(cost) = ritual_cost(choice) {
        let slot = current
            .pointer("/inventory/relic")
            .and_then(Value::as_object)
            .and_then(|items| {
                items
                    .iter()
                    .find(|(_, item)| item.get("id").and_then(Value::as_str) == Some(cost))
            })
            .map(|(slot, _)| slot.clone())
            .ok_or_else(|| RuleError::bad_request("缺少仪式所需收藏品"))?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic inventory")
            .remove(&slot);
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        if !reward.is_empty() {
            let mut path = WEAKENINGS.to_vec();
            path.push(reward);
            crate::ext::ext_set_i64(state, &path, 1)?;
        }
    }
    let stage = match choice {
        "choice_ro6_end2_3" => Some("ro6_b_5"),
        "choice_ro6_end2_6" => Some("ro6_b_5_b"),
        "choice_ro6_end4_3" => Some(ASH_PIT),
        _ => None,
    };
    if let Some(stage) = stage {
        if stage == ASH_PIT && !explorer_available(state, current) {
            return Err(RuleError::bad_request("探险者不在，不能进入灰坑"));
        }
        if choice == "choice_ro6_end2_6" && !has_relic(current, PACT) {
            return Err(RuleError::bad_request("缺少祭日之契"));
        }
        let seq = next_event_index(state)?;
        out.events
            .push(queue_battle(state, current, detail, stage, seq)?);
        out.map_changed = true;
    } else {
        match choice {
            "choice_ro6_end2_1" | "choice_ro6_end2_4" | "choice_ro6_end2_7"
                if !continues(current) =>
            {
                out.pushes.extend(notify_ending(player, "ro6_ending_2"));
            }
            "choice_ro6_end2_2" | "choice_ro6_end4_2" => {
                let (zone, node, ..) = cursor_node_with_index(current)
                    .ok_or_else(|| RuleError::internal("命运节点位置缺失"))?;
                let zone_id = current["map"]["zones"][&zone]["id"].as_str()
                    .ok_or_else(|| RuleError::internal("命运区域缺少 ID"))?.to_owned();
                current["module"]["gridZone"]["zones"][&zone_id]["nodes"][&node]["state"] =
                    json!(1);
                if choice == "choice_ro6_end2_2" {
                    super::super::blackstream_mechanics::mark_fate(state, current, &mut out.pushes)?;
                    out.map_changed = true;
                }
            }
            "choice_ro6_chimera2_1" => {
                let gold = player["property"]["gold"].as_i64().unwrap_or(0).max(0);
                add_property_i64(player, "gold", -gold);
                run_counter_add(state, &["goldSpent"], gold);
                out.pushes.extend(super::super::blackstream_relics::gain(state, pkg, detail, current, player, reward, now)?);
            }
            "choice_ro6_sacrifice2_20" => {
                out.pushes.extend(scrap::consume_by_kind(pkg, current, scrap::Kind::Goods, 2, now, Some(choice))?);
                scrap::removal_delta(state, current)?;
            }
            "choice_ro6_sacrifice2_21" | "choice_ro6_end5_3" => {
                out.pushes.extend(super::super::blackstream_relics::gain(state, pkg, detail, current, player, reward, now)?);
            }
            "choice_ro6_end5_1" => {
                reward_relic(
                    state,
                    pkg,
                    detail,
                    current,
                    player,
                    &mut out.pushes,
                    now,
                    choice,
                    true,
                )?;
            }
            "choice_ro6_revive_3" => {
                crate::ext::ext_set_i64(state, RESCUE_SEEN, 1)?;
            }
            "choice_ro6_revive_1" => {
                crate::ext::ext_set_i64(state, RESCUE_SEEN, 1)?;
                if crate::ext::ext_get_i64(state, EXPLORER) != Some(1) || has_relic(current, OMEN) {
                    return Err(RuleError::bad_request("当前没有走散的探险者可救援"));
                }
                let maximum = player["property"]["hp"]["max"].as_i64().unwrap_or(0);
                add_hp(player, "max", -(maximum / 2));
                clamp_hp_current(player);
                out.pushes.extend(super::super::blackstream_relics::gain(state, pkg, detail, current, player, OMEN, now)?);
            }
            "choice_ro6_end4_1" if !explorer_available(state, current) => {
                return Err(RuleError::bad_request("探险者不在，不能调查大红按钮"));
            }
            "choice_ro6_end1_1" => {
                add_property_i64(player, "gold", -50);
                run_counter_add(state, &["goldSpent"], 50);
                out.map_changed |=
                    super::super::blackstream_mechanics::mark_fate(state, current, &mut out.pushes)?;
            }
            "choice_ro6_end1_2" => {
                reward_relic(
                    state,
                    pkg,
                    detail,
                    current,
                    player,
                    &mut out.pushes,
                    now,
                    choice,
                    false,
                )?;
            }
            "choice_ro6_bomb1_1" => {
                let id = super::super::blackstream_effects::SANDBOX_ALPHA;
                if !super::super::blackstream_mechanics::has_relic(current, id) {
                    out.pushes.extend(super::super::blackstream_relics::gain(state, pkg, detail, current, player, id, now)?);
                }
            }
            "choice_ro6_bomb1_2" => {
                if let Some(id) =
                    scrap::random_id(pkg, |kind| kind == scrap::Kind::Move, now, choice)
                {
                    out.pushes
                        .extend(scrap::gain(state, pkg, current, &id, now)?);
                }
            }
            "choice_ro6_wish_3" | "choice_ro6_wish_8" => {
                add_property_i64(player, "gold", -4);
                run_counter_add(state, &["goldSpent"], 4);
            }
            choice if choice.starts_with("choice_ro6_wish_") => {
                if let Some(id) = preview {
                    out.pushes.extend(super::super::blackstream_relics::gain(state, pkg, detail, current, player, id, now)?);
                }
            }
            _ => {}
        }
        if choice.starts_with("choice_ro6_bomb1_") {
            crate::ext::ext_set_i64(state, INFORMANT, 1)?;
        }
        if scene_options(next).is_some() {
            let seq = next_event_index(state)?;
            out.events
                .push(json!({"index":format!("e_{seq}"),"type":"SCENE","content":{
                    "scene":super::super::choice::pinned_scene_content(detail, current, player, next)
                }}));
            set_event_seq(state, seq + 1)?;
        }
    }
    Ok(out)
}

fn reward_relic(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    pushes: &mut Vec<Value>,
    now: i64,
    salt: &str,
    premium: bool,
) -> Result<(), RuleError> {
    let pool = if premium { "pool_treasure" } else { "node_story_curiosity_and_death" };
    if let Some(id) = super::super::blackstream_relics::draw(state, detail, current, pool, now, salt, 1)
        .pop().or_else(|| super::super::blackstream_relics::fallback(current))
    {
        pushes.extend(super::super::blackstream_relics::gain(state, pkg, detail, current, player, &id, now)?);
        let id = super::super::blackstream_difficulty::relic_variant(pkg, current, &id).unwrap_or(&id);
        pushes.push(push::random_relic(id));
    }
    Ok(())
}

pub(in crate::rlv2) fn battle_started(state: &mut PlayerState) -> Result<(), RuleError> {
    crate::ext::ext_remove(state, BATTLE)?;
    Ok(())
}
