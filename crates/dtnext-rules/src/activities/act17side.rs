//! 「愚人号」的探索地图、审判庭纪要、宝箱与小帮手。

mod content;

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use self::content::{Group, Source};
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::RuleError;

pub(crate) const ORIGINAL: &str = "act17side";
pub(crate) const REISSUE: &str = "act17sre";
pub const RETRO: &str = "permanent_sub_4_Stultifera_Navis";
pub(crate) const ORIGINAL_COMPASS: &str = "act17side_token_compass";
pub(crate) const REISSUE_COMPASS: &str = "act17side_token_compass_rep_1";
pub(crate) const ORIGINAL_SHOP: &str = "shop_act17side";
pub(crate) const REISSUE_SHOP: &str = "shop_act17sre";
const TYPE: &str = "TYPE_ACT17SIDE";
const SAVE: &str = "deepSea";
const AVAILABLE: i64 = 1;
const DONE: i64 = 2;
const READ: i64 = 1;
const ENDING: i64 = 3;
const FAVOR_BONUS_CHARS: [&str; 4] = [
    "char_1023_ghost2",
    "char_4009_irene",
    "char_4042_lumen",
    "char_433_windft",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechBranch {
    pub tech_tree_id: String,
    pub branch_id: String,
}

pub enum Action {
    Discover {
        place: String,
    },
    Node {
        place: String,
        node: String,
    },
    Story {
        place: String,
        node: String,
        story: String,
    },
    Treasure {
        place: String,
        node: String,
        treasure: String,
    },
    UnlockTech {
        place: String,
        node: String,
        tech: String,
    },
    ActivateTech {
        tech: String,
    },
    Choice {
        place: String,
        node: String,
        index: usize,
    },
    Event {
        place: Option<String>,
        node: Option<String>,
        event: String,
    },
    Branches {
        branches: Vec<TechBranch>,
    },
}

#[derive(Default)]
pub struct Outcome {
    pub items: Option<Vec<Value>>,
    pub landmark: Option<String>,
}

pub(crate) fn is_stage(stage: &str) -> bool {
    stage.starts_with("act17side_")
}

pub(crate) fn battle_group(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    is_retro: bool,
) -> Result<Option<String>, RuleError> {
    let Some(group) = current_group(state, package, now)? else {
        return Ok(None);
    };
    if is_retro && group.id != RETRO || !group.is_stage_open(package, stage, now) {
        return Ok(None);
    }
    let Some(node) = group.stage_node(stage) else {
        return Ok(None);
    };
    let Some(place) = group.nodes[node].str("PlaceId") else {
        return Ok(None);
    };
    let zone = place_zone(&group, place)?;
    let ready = zone_ready(state, &group, package, now, zone)
        && (stage_state(state, stage) >= 2
            || (step(state, "places", place) == DONE
                && node_unlockable(state, &group, node, group.nodes[node])));
    Ok(ready.then(|| group.id.to_owned()))
}

pub(crate) fn equipped(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
) -> Result<Vec<String>, RuleError> {
    let Some(group) = Group::load(package, group_id)? else {
        return Ok(Vec::new());
    };
    Ok(group
        .tech_trees
        .keys()
        .copied()
        .filter_map(|tech| {
            let branch = state.get_str(&[SAVE, "techTrees", tech, "branch"])?;
            (state.get_i64(&[SAVE, "techTrees", tech, "state"]) == Some(DONE)
                && group
                    .branches
                    .get(branch.as_str())
                    .and_then(|row| row.str("TechTreeId"))
                    == Some(tech))
            .then(|| tech.to_owned())
        })
        .collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BattleFacts {
    pub group: String,
    pub tech: Option<Vec<String>>,
    pub enemy: Value,
    pub extra: Value,
    pub compass: i64,
}

pub fn settle_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    complete_state: i64,
    facts: &BattleFacts,
) -> Result<(), RuleError> {
    if complete_state < 2 {
        return Ok(());
    }
    let Some(group) = Group::load(package, &facts.group)? else {
        return Ok(());
    };
    if let Some(node) = group.stage_node(stage) {
        if let Some(place) = group.nodes[node].str("PlaceId") {
            advance(state, "places", place, DONE)?;
        }
        complete_node(state, node)?;
    }
    crate::mission::on_deepsea_battle_finish(
        state,
        package,
        now,
        &crate::mission::DeepSeaBattleMissionCtx {
            activity_id: group.id,
            stage_id: stage,
            complete_state,
            is_practice: false,
            enemy_stats: &facts.enemy,
            extra_info: &facts.extra,
            tech_tree_ids: facts.tech.as_deref().unwrap_or(&[]),
            tech_recorded: facts.tech.is_some(),
            compass_gain: facts.compass,
        },
    )?;
    refresh_group(state, package, &group, now)
}

pub(crate) fn compass_group(item: &str) -> Option<&'static str> {
    match item {
        ORIGINAL_COMPASS => Some(ORIGINAL),
        REISSUE_COMPASS => Some(REISSUE),
        _ => None,
    }
}

pub(crate) fn medal_group(package: &Package, now: i64) -> Option<&'static str> {
    [REISSUE, ORIGINAL].into_iter().find(|id| {
        package
            .record("activity_table", "BasicInfo", id)
            .is_some_and(|row| {
                row.i64("StartTime")
                    .zip(row.i64("EndTime"))
                    .is_some_and(|(start, end)| (start..=end).contains(&now))
            })
    })
}

pub(crate) fn score_shop_activity(package: &Package, now: i64) -> Option<&'static str> {
    [REISSUE, ORIGINAL].into_iter().find(|id| {
        package
            .record("activity_table", "BasicInfo", id)
            .is_some_and(|row| {
                row.i64("StartTime")
                    .zip(row.i64("RewardEndTime"))
                    .is_some_and(|(start, end)| (start..=end).contains(&now))
            })
    })
}

pub(crate) fn grant_compass(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let Some(group) = compass_group(&reward.id) else {
        return Ok(false);
    };
    let shop = shop_id(group);
    let path = ["tshop", shop, "coin"];
    let coin = state
        .get_i64(&path)
        .or_else(|| state.get_i64(&["activity", TYPE, group, "coin"]))
        .unwrap_or_default()
        .saturating_add(reward.count);
    state.set_i64(&path, coin)?;
    state.set_i64(&["activity", TYPE, group, "coin"], coin)?;
    Ok(true)
}

fn shop_id(group: &str) -> &'static str {
    if group == ORIGINAL {
        ORIGINAL_SHOP
    } else {
        REISSUE_SHOP
    }
}

pub(crate) fn first_compass(stage: &str, ap: i64) -> i64 {
    match stage.strip_prefix("act17side_") {
        Some("01" | "02" | "03") => 30,
        Some("04" | "05") => 40,
        Some("06" | "07") => 60,
        Some("08" | "09" | "10") => 80,
        Some("ex01" | "ex02") => 40,
        Some("ex03" | "ex04" | "ex05" | "ex06") => 60,
        Some("ex07" | "ex08") => 80,
        Some("s01_a" | "s01_b") => 40,
        Some("s02_a" | "s02_b") => 60,
        Some("s03_a" | "s03_b" | "s04_a" | "s04_b") => 80,
        Some("s05") => 100,
        _ => ap,
    }
}

pub(crate) fn battle_favor(
    state: &mut PlayerState,
    group: Option<&str>,
    inst: &str,
    base: i64,
) -> f64 {
    let boosted = matches!(group, Some(ORIGINAL | REISSUE))
        && state
            .get_str(&["troop", "chars", inst, "charId"])
            .is_some_and(|id| FAVOR_BONUS_CHARS.contains(&id.as_str()));
    base as f64 * if boosted { 1.5 } else { 1.0 }
}

fn denied(message: &str) -> RuleError {
    RuleError::bad_request(message)
}

fn flag(state: &mut PlayerState, path: &[&str]) -> bool {
    match state.get(path) {
        Some(Value::Bool(value)) => value,
        Some(Value::Number(value)) => value.as_i64().unwrap_or_default() > 0,
        _ => false,
    }
}

fn step(state: &mut PlayerState, part: &str, id: &str) -> i64 {
    state.get_i64(&[SAVE, part, id]).unwrap_or_default()
}

fn advance(state: &mut PlayerState, part: &str, id: &str, value: i64) -> Result<(), RuleError> {
    if step(state, part, id) < value {
        state.set_i64(&[SAVE, part, id], value)?;
    }
    Ok(())
}

fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
}

fn list_strings(list: Option<List<'_>>) -> impl Iterator<Item = &str> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.str(i)))
        .filter(|id| !id.is_empty())
}

fn options(row: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    row.list("OptionList")
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)))
}

fn available(state: &mut PlayerState, group: &Group<'_>, now: i64, rewards: bool) -> bool {
    if stage_state(state, "main_01-10") < 2 {
        return false;
    }
    match group.source {
        Source::Activity {
            start,
            end,
            reward_end,
        } => (start..=if rewards { reward_end } else { end }).contains(&now),
        Source::Retro { start } => {
            now >= start && flag(state, &["retro", "block", group.id, "open"])
        }
    }
}

fn cleared_node(state: &mut PlayerState, group: &Group<'_>, node: &str) -> bool {
    if let Some(battle) = group.battles.get(node) {
        return battle
            .str("StageId")
            .is_some_and(|stage| stage_state(state, stage) >= 2);
    }
    step(state, "nodes", node) == DONE
}

fn zone_ready(
    state: &mut PlayerState,
    group: &Group<'_>,
    package: &Package,
    now: i64,
    zone: &str,
) -> bool {
    group.zone_open(package, zone, now)
        && group.zones[zone]
            .str("UnlockPlaceId")
            .filter(|id| !id.is_empty())
            .is_none_or(|place| {
                group.nodes.iter().any(|(&id, row)| {
                    row.str("PlaceId") == Some(place)
                        && row.i64("NodeType") == Some(ENDING)
                        && cleared_node(state, group, id)
                })
            })
}

fn node_unlockable(
    state: &mut PlayerState,
    group: &Group<'_>,
    node: &str,
    row: Record<'_>,
) -> bool {
    if step(state, "nodes", node) >= AVAILABLE || cleared_node(state, group, node) {
        return true;
    }
    if row
        .str("PlaceId")
        .is_some_and(|place| place.starts_with("p5_"))
    {
        return mirror_node_ready(state, group, node, row);
    }
    if group.treasures.get(node).is_some_and(|treasure| {
        list_strings(treasure.list("MissionIdList")).any(|id| {
            group.mission(id).is_some_and(|mission| {
                matches!(
                    mission.str("Template"),
                    Some("CompleteAnyStage" | "CompleteStageAct")
                ) && mission
                    .list("Param")
                    .and_then(|params| params.str(1))
                    .is_some_and(|stage| stage_state(state, stage) >= 2)
            })
        })
    }) {
        return true;
    }
    let mut incoming = group
        .mainline
        .values()
        .filter(|rule| rule.str("FocusNodeId") == Some(node));
    let ready = |state: &mut PlayerState, rule: &Record<'_>| {
        rule.str("NodeId")
            .filter(|id| !id.is_empty())
            .is_none_or(|id| cleared_node(state, group, id))
    };
    if let Some(rule) = incoming.next() {
        return ready(state, rule) || incoming.any(|rule| ready(state, rule));
    }
    // The last map tracks its exploration through choices at the same place.
    if let Some(rule) = group
        .nodes
        .values()
        .filter(|candidate| {
            candidate.str("PlaceId") == row.str("PlaceId")
                && candidate.i64("SortId").unwrap_or_default()
                    < row.i64("SortId").unwrap_or_default()
        })
        .max_by_key(|candidate| candidate.i64("SortId").unwrap_or_default())
    {
        return rule
            .str("NodeId")
            .is_some_and(|id| cleared_node(state, group, id));
    }
    row.str("ChapterId").is_none_or(|chapter| {
        group.nodes.iter().any(|(&id, candidate)| {
            candidate.str("ChapterId") == Some(chapter) && cleared_node(state, group, id)
        }) || !group.mainline.values().any(|rule| {
            rule.str("FocusNodeId")
                .and_then(|id| group.nodes.get(id))
                .is_some_and(|target| target.str("ChapterId") == Some(chapter))
        })
    })
}

const MIRROR_FORKS: [(&str, &str, &str, &str); 4] = [
    (
        "node_choice5_1",
        "node_battle_s01_a",
        "node_battle_s01_b",
        "node_event5_14",
    ),
    (
        "node_choice5_4",
        "node_battle_s02_a",
        "node_battle_s02_b",
        "node_event5_15",
    ),
    (
        "node_choice5_7",
        "node_battle_s03_a",
        "node_battle_s03_b",
        "node_event5_16",
    ),
    (
        "node_choice5_10",
        "node_battle_s04_a",
        "node_battle_s04_b",
        "node_event5_17",
    ),
];

fn mirror_node_ready(
    state: &mut PlayerState,
    group: &Group<'_>,
    node: &str,
    row: Record<'_>,
) -> bool {
    let rank = row.i64("SortId").unwrap_or_default();
    if rank >= 45 {
        return match rank {
            45 => {
                cleared_node(state, group, MIRROR_FORKS[3].1)
                    || cleared_node(state, group, MIRROR_FORKS[3].2)
            }
            46 => cleared_node(state, group, "node_choice5_13"),
            47 => cleared_node(state, group, "node_event5_13"),
            _ => cleared_node(state, group, "node_battle_s05"),
        };
    }
    let Some((part, step_in_part)) = rank
        .checked_sub(1)
        .filter(|&n| n >= 0)
        .map(|n| (n as usize / 11, n % 11))
    else {
        return false;
    };
    let (choice, battle_a, battle_b, alternate) = MIRROR_FORKS[part];
    let won = cleared_node(state, group, battle_a) || cleared_node(state, group, battle_b);
    let selection = choice_status(state, choice);
    let chose = |idx| selection.get(idx).and_then(Value::as_i64) == Some(DONE);
    let option_event = |offset| format!("node_event5_{}", part * 3 + offset);
    let option_choice = |offset| format!("node_choice5_{}", part * 3 + offset);
    match step_in_part {
        0 => {
            part == 0
                || cleared_node(state, group, MIRROR_FORKS[part - 1].1)
                || cleared_node(state, group, MIRROR_FORKS[part - 1].2)
        }
        1 => cleared_node(state, group, choice),
        2 => won,
        3 => cleared_node(state, group, alternate) && !chose(0),
        4 => cleared_node(state, group, &option_choice(2)),
        5 => cleared_node(state, group, alternate) && !chose(1),
        6 => cleared_node(state, group, &option_choice(3)),
        7 | 8 => {
            let branch = usize::from(node == battle_b);
            (chose(branch) && cleared_node(state, group, &option_event(1)))
                || cleared_node(state, group, &option_event(branch + 2))
        }
        9 => cleared_node(state, group, battle_a),
        10 => cleared_node(state, group, battle_b),
        _ => false,
    }
}

fn place_zone<'a>(group: &Group<'a>, place: &str) -> Result<&'a str, RuleError> {
    group
        .places
        .get(place)
        .and_then(|row| row.str("ZoneId"))
        .ok_or_else(|| denied("愚人号地点不存在"))
}

fn require_node(
    state: &mut PlayerState,
    group: &Group<'_>,
    package: &Package,
    now: i64,
    place: &str,
    node: &str,
) -> Result<(), RuleError> {
    let zone = place_zone(group, place)?;
    let row = group
        .nodes
        .get(node)
        .copied()
        .filter(|row| row.str("PlaceId") == Some(place))
        .ok_or_else(|| denied("愚人号节点与地点不匹配"))?;
    if !zone_ready(state, group, package, now, zone)
        || step(state, "places", place) != DONE
        || !node_unlockable(state, group, node, row)
    {
        return Err(denied("愚人号节点尚未解锁"));
    }
    Ok(())
}

struct Treasure<'a> {
    id: &'a str,
    node: &'a str,
    legacy_node: bool,
}

impl<'a> Treasure<'a> {
    fn from_row(period: &str, row: Record<'a>) -> Option<Self> {
        Some(Self {
            id: row.str("TreasureId")?,
            node: row.str("NodeId")?,
            legacy_node: matches!(period, ORIGINAL | RETRO),
        })
    }

    fn opened(&self, state: &mut PlayerState) -> bool {
        step(state, "treasures", self.id) >= READ
            || (self.legacy_node && step(state, "treasures", self.node) >= READ)
    }
}

pub(crate) fn medal_treasure_count(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    wanted: &[String],
) -> Option<i64> {
    let period = medal_group(package, now)?;
    state.get(&[SAVE, "treasures"])?.as_object()?;
    let rows = content::treasure_rows(package, period)?;
    // 现行勋章清单用复刻 TreasureId。通过两期表中的同一 NodeId 对应到首开宝箱。
    let rerun = (period == ORIGINAL).then(|| content::treasure_rows(package, REISSUE)).flatten();
    let wanted: BTreeSet<_> = wanted.iter().map(String::as_str).collect();
    let mut count = 0;
    for row in rows.into_values() {
        let treasure = Treasure::from_row(period, row)?;
        let listed = wanted.contains(treasure.id) || rerun.as_ref()
            .and_then(|rows| rows.get(treasure.node)?.str("TreasureId"))
            .is_some_and(|id| wanted.contains(id));
        if listed && treasure.opened(state) {
            count += 1;
        }
    }
    Some(count)
}

fn mission_ready(state: &mut PlayerState, package: &Package, group: &Group<'_>, id: &str) -> bool {
    group.mission(id).is_some()
        && crate::mission::deepsea_mission_ready(state, package, group.id, id)
}

fn missions_ready(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    row: Record<'_>,
) -> bool {
    list_strings(row.list("MissionIdList")).all(|id| mission_ready(state, package, group, id))
}

fn complete_node(state: &mut PlayerState, node: &str) -> Result<(), RuleError> {
    advance(state, "nodes", node, DONE)
}

fn refresh_logs(state: &mut PlayerState, group: &Group<'_>) -> Result<(), RuleError> {
    let mut chapters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (&id, row) in &group.archives {
        let Some(chapter) = row.str("ChapterId").filter(|value| !value.is_empty()) else {
            continue;
        };
        let target = row.str("NodeId").unwrap_or_default();
        let unlocked = match row.i64("UnlockCondition").unwrap_or_default() {
            0 => true,
            1 => stage_state(state, target) >= row.i64("StageParam").unwrap_or(1),
            2 => cleared_node(state, group, target),
            _ => false,
        };
        if unlocked {
            chapters.entry(chapter).or_default().push(id);
        }
    }
    for (chapter, mut items) in chapters {
        items.sort_by_key(|id| {
            id.rsplit_once('_')
                .and_then(|(_, index)| index.parse::<u32>().ok())
        });
        let mut saved = state
            .get(&[SAVE, "logs", chapter])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        for id in items {
            if !saved.iter().any(|entry| entry.as_str() == Some(id)) {
                saved.push(json!(id));
            }
        }
        state.set_value(&[SAVE, "logs", chapter], Value::Array(saved))?;
    }
    Ok(())
}

fn refresh_group(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    now: i64,
) -> Result<(), RuleError> {
    if matches!(group.source, Source::Activity { .. }) {
        let path = ["activity", TYPE, group.id];
        if !flag(state, &["activity", TYPE, group.id, "isOpen"]) {
            let mut saved = state
                .get(&path)
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            saved.insert("isOpen".to_owned(), Value::Bool(true));
            saved.entry("coin").or_insert_with(|| {
                json!(state
                    .get_i64(&["tshop", shop_id(group.id), "coin"])
                    .unwrap_or_default())
            });
            saved.entry("favorList").or_insert(json!(FAVOR_BONUS_CHARS));
            state.set_value(&path, Value::Object(saved))?;
        }
    }
    for part in [
        "places",
        "nodes",
        "choices",
        "events",
        "treasures",
        "stories",
        "techTrees",
        "logs",
    ] {
        if !state.contains(&[SAVE, part]) {
            state.set_value(&[SAVE, part], json!({}))?;
        }
    }
    if let Source::Activity { start, .. } = group.source {
        let marker = &["act17side", "treasureRound"];
        if group.id == REISSUE && crate::ext::ext_get_i64(state, marker) != Some(start) {
            for &row in group.treasures.values() {
                if let Some(treasure) = Treasure::from_row(group.id, row) {
                    if step(state, "nodes", treasure.node) == DONE && !treasure.opened(state) {
                        state.set_i64(&[SAVE, "nodes", treasure.node], AVAILABLE)?;
                    }
                }
            }
            crate::ext::ext_set_i64(state, marker, start)?;
        }
    }
    let zones: BTreeSet<_> = group
        .zones
        .keys()
        .copied()
        .filter(|zone| zone_ready(state, group, package, now, zone))
        .collect();
    let mut visible = BTreeSet::new();
    for (&node, &row) in &group.nodes {
        let Some(place) = row.str("PlaceId") else {
            continue;
        };
        if cleared_node(state, group, node) {
            complete_node(state, node)?;
            visible.insert(place);
        } else if group.places[place]
            .str("ZoneId")
            .is_some_and(|zone| zones.contains(zone))
            && node_unlockable(state, group, node, row)
        {
            visible.insert(place);
            if step(state, "places", place) == DONE {
                advance(state, "nodes", node, AVAILABLE)?;
            }
        }
    }
    for (&id, row) in &group.places {
        let zone_open = row.str("ZoneId").is_some_and(|zone| zones.contains(zone));
        if zone_open
            && (visible.contains(id) || row.str("LockEventId").is_some_and(|id| !id.is_empty()))
            || matches!(id, "p1_1" | "p2_1" | "p3_1" | "p4_1" | "p5_1")
        {
            advance(state, "places", id, AVAILABLE)?;
        }
    }
    for (&node, &row) in &group.choices {
        let mut selection = choice_status(state, node);
        for (index, option) in options(row).enumerate() {
            let status = if selection.get(index).and_then(Value::as_i64) == Some(DONE) {
                DONE
            } else if choice_open(state, option) {
                AVAILABLE
            } else {
                0
            };
            if let Some(value) = selection.get_mut(index) {
                *value = json!(status);
            } else {
                selection.push(json!(status));
            }
        }
        state.set_value(&[SAVE, "choices", node], Value::Array(selection))?;
    }
    refresh_logs(state, group)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(group) = current_group(state, package, now)? else {
        return Ok(());
    };
    crate::mission::refresh_deepsea_missions(state, package, now, group.id)?;
    refresh_group(state, package, &group, now)
}

fn current_group<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
) -> Result<Option<Group<'a>>, RuleError> {
    if stage_state(state, "main_01-10") < 2 {
        return Ok(None);
    }
    if let Some(id) = medal_group(package, now) {
        return Group::load(package, id);
    }
    if !flag(state, &["retro", "block", RETRO, "open"]) {
        return Ok(None);
    }
    Ok(Group::load(package, RETRO)?.filter(|group| available(state, group, now, false)))
}

fn choice_status(state: &mut PlayerState, node: &str) -> Vec<Value> {
    state
        .get(&[SAVE, "choices", node])
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
}

fn choice_open(state: &mut PlayerState, option: Record<'_>) -> bool {
    let read = |state: &mut PlayerState, event| step(state, "events", event) == READ;
    match option.str("EventId") {
        Some("event2_2" | "event2_5") => read(state, "event2_3"),
        Some("event2_7") => read(state, "event2_4"),
        Some("event2_11") => read(state, "event2_9") && read(state, "event2_12"),
        _ => true,
    }
}

fn select_choice(
    state: &mut PlayerState,
    group: &Group<'_>,
    node: &str,
    index: usize,
) -> Result<(), RuleError> {
    let row = *group
        .choices
        .get(node)
        .ok_or_else(|| denied("愚人号抉择不存在"))?;
    let options: Vec<_> = options(row).collect();
    let option = options
        .get(index)
        .ok_or_else(|| denied("愚人号抉择选项不存在"))?;
    if !choice_open(state, *option) {
        return Err(denied("愚人号抉择选项尚未解锁"));
    }
    let mut selection = choice_status(state, node);
    selection.resize(options.len(), json!(AVAILABLE));
    if selection[index].as_i64() == Some(DONE) {
        return Ok(());
    }
    let already_selected = selection.iter().enumerate().any(|(i, value)| {
        value.as_i64() == Some(DONE) && options[i].bool("CanRepeat") != Some(true)
    });
    if row.bool("IsDisposable") == Some(true)
        && option.bool("CanRepeat") != Some(true)
        && already_selected
    {
        return Err(denied("愚人号抉择已完成"));
    }
    selection[index] = json!(DONE);
    state.set_value(&[SAVE, "choices", node], Value::Array(selection))?;
    complete_node(state, node)
}

fn read_event(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    now: i64,
    place: Option<&str>,
    node: Option<&str>,
    event: &str,
) -> Result<(), RuleError> {
    if !group.events.contains_key(event) {
        return Err(denied("愚人号事件不存在"));
    }
    if step(state, "events", event) >= READ {
        return Ok(());
    }
    if let Some(place) = place {
        let zone = place_zone(group, place)?;
        if !zone_ready(state, group, package, now, zone) || step(state, "places", place) != DONE {
            return Err(denied("愚人号事件的地点尚未发现"));
        }
        if group.places[place].str("LockEventId") == Some(event) {
            return advance(state, "events", event, READ);
        }
    }
    for (&id, row) in &group.nodes {
        let Some(home) = row.str("PlaceId") else {
            continue;
        };
        if place.is_some_and(|place| place != home) || node.is_some_and(|node| node != id) {
            continue;
        }
        let primary = group.event_nodes.get(id).and_then(|row| row.str("EventId")) == Some(event);
        let ending = [
            group.event_nodes.get(id),
            group.treasures.get(id),
            group.tech_nodes.get(id),
        ]
        .into_iter()
        .flatten()
        .any(|row| row.str("EndEventId") == Some(event));
        let selected = group.choices.get(id).is_some_and(|row| {
            let status = choice_status(state, id);
            options(*row).enumerate().any(|(index, option)| {
                option.str("EventId") == Some(event)
                    && status.get(index).and_then(Value::as_i64) == Some(DONE)
            })
        });
        if primary || selected || (ending && cleared_node(state, group, id)) {
            require_node(state, group, package, now, home, id)?;
            advance(state, "events", event, READ)?;
            if primary {
                complete_node(state, id)?;
            }
            return Ok(());
        }
    }
    Err(denied("愚人号事件尚不可阅读"))
}

pub(crate) fn convert_repeat_reward(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    reward: &RewardBundle,
) -> Vec<RewardBundle> {
    let unchanged = || vec![reward.clone()];
    if activity_id != REISSUE || !matches!(reward.item_type.as_str(), "FURN" | "CHAR_SKIN") {
        return unchanged();
    }
    let Some(list) = package
        .record("replicate_table", "Replications", activity_id)
        .and_then(|row| row.list("ReplicateList"))
    else {
        return unchanged();
    };
    let Some((item, token)) = (0..list.len())
        .filter_map(|i| list.table(i))
        .find_map(|entry| {
            let item = entry.table("Item")?;
            (item.str("Id") == Some(reward.id.as_str())).then_some(())?;
            Some((item, entry.table("ReplicateTokenItem")?))
        })
    else {
        return unchanged();
    };
    let owned = if reward.item_type == "FURN" {
        state
            .get_i64(&["building", "furniture", &reward.id, "count"])
            .unwrap_or_default()
    } else {
        i64::from(flag(state, &["skin", "characterSkins", &reward.id]))
    };
    let missing = item
        .i64("Count")
        .unwrap_or(1)
        .saturating_sub(owned)
        .clamp(0, reward.count);
    let mut token = RewardBundle::from_record(package, token);
    token.count = token.count.saturating_mul(reward.count - missing);
    [
        RewardBundle::new(&reward.id, missing, &reward.item_type),
        token,
    ]
    .into_iter()
    .filter(|reward| reward.count > 0)
    .collect()
}

fn open_treasure(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group: &Group<'_>,
    place: &str,
    node: &str,
    treasure: &str,
) -> Result<Vec<Value>, RuleError> {
    let row = *group.treasures.get(node)
        .ok_or_else(|| denied("愚人号宝箱与节点不匹配"))?;
    let treasure = Treasure::from_row(group.id, row)
        .filter(|entry| entry.id == treasure)
        .ok_or_else(|| denied("愚人号宝箱与节点不匹配"))?;
    if group.nodes.get(node).and_then(|row| row.str("PlaceId")) != Some(place) {
        return Err(denied("愚人号宝箱与地点不匹配"));
    }
    if treasure.opened(state) {
        return Ok(Vec::new());
    }
    if !missions_ready(state, package, group, row) {
        return Err(denied("愚人号宝箱任务尚未完成"));
    }
    if matches!(group.source, Source::Activity { end, .. } if now > end) {
        if step(state, "places", place) != DONE || step(state, "nodes", node) < AVAILABLE {
            return Err(denied("愚人号宝箱尚未发现"));
        }
    } else {
        require_node(state, group, package, now, place, node)?;
    }
    let mut rewards = Vec::new();
    if matches!(group.source, Source::Activity { .. }) {
        let list = row
            .list("RewardList")
            .ok_or_else(|| RuleError::internal("愚人号宝箱缺少奖励"))?;
        rewards = RewardBundle::from_list(package, list)
            .iter()
            .flat_map(|reward| convert_repeat_reward(state, package, group.id, reward))
            .collect();
    }
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    for item in &granted.items {
        crate::mission::on_deepsea_coin_gain(state, package, now, group.id, &item.id, item.count)?;
    }
    advance(state, "treasures", treasure.id, READ)?;
    complete_node(state, node)?;
    Ok(granted.reward_items)
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    action: Action,
) -> Result<Outcome, RuleError> {
    let group = Group::load(package, group_id)?.ok_or_else(|| denied("愚人号入口不存在"))?;
    let claiming = matches!(action, Action::Treasure { .. });
    let advances_medals = matches!(
        action,
        Action::Treasure { .. } | Action::ActivateTech { .. }
    );
    if !available(state, &group, now, claiming)
        || (matches!(group.source, Source::Retro { .. })
            && Group::load(package, REISSUE)?
                .is_some_and(|rerun| available(state, &rerun, now, false)))
    {
        return Err(denied("愚人号入口未开放"));
    }
    refresh_group(state, package, &group, now)?;
    let mut outcome = Outcome::default();
    match action {
        Action::Discover { place } => {
            let zone = place_zone(&group, &place)?;
            if !zone_ready(state, &group, package, now, zone)
                || step(state, "places", &place) < AVAILABLE
            {
                return Err(denied("愚人号地点尚不可探索"));
            }
            advance(state, "places", &place, DONE)?;
        }
        Action::Node { place, node } => {
            require_node(state, &group, package, now, &place, &node)?;
            let landmark = group.landmarks.get(node.as_str());
            if step(state, "nodes", &node) < DONE {
                outcome.landmark = landmark
                    .and_then(|row| row.str("LandmarkId"))
                    .map(str::to_owned);
            }
            if landmark.is_some()
                || group.nodes[node.as_str()].i64("NodeType") == Some(ENDING)
                || cleared_node(state, &group, &node)
            {
                complete_node(state, &node)?;
            }
        }
        Action::Story { place, node, story } => {
            require_node(state, &group, package, now, &place, &node)?;
            if group
                .stories
                .get(node.as_str())
                .and_then(|row| row.str("StoryKey"))
                != Some(story.as_str())
            {
                return Err(denied("愚人号剧情与节点不匹配"));
            }
            advance(state, "stories", &story, READ)?;
            complete_node(state, &node)?;
        }
        Action::Treasure {
            place,
            node,
            treasure,
        } => {
            outcome.items = Some(open_treasure(
                state, package, now, &group, &place, &node, &treasure,
            )?);
        }
        Action::UnlockTech { place, node, tech } => {
            require_node(state, &group, package, now, &place, &node)?;
            let row = *group
                .tech_nodes
                .get(node.as_str())
                .filter(|row| row.str("TechTreeId") == Some(tech.as_str()))
                .ok_or_else(|| denied("小帮手组件与节点不匹配"))?;
            if step(state, "events", group.tech_tree_unlock_event) < READ
                || !missions_ready(state, package, &group, row)
            {
                return Err(denied("小帮手组件尚未解锁"));
            }
            if state
                .get_i64(&[SAVE, "techTrees", &tech, "state"])
                .unwrap_or_default()
                == 0
            {
                state.set_value(
                    &[SAVE, "techTrees", &tech],
                    json!({"state": AVAILABLE, "branch": ""}),
                )?;
            }
            complete_node(state, &node)?;
        }
        Action::ActivateTech { tech } => {
            let row = group
                .tech_trees
                .get(tech.as_str())
                .ok_or_else(|| denied("小帮手组件不存在"))?;
            let progress = state
                .get_i64(&[SAVE, "techTrees", &tech, "state"])
                .unwrap_or_default();
            if progress < AVAILABLE {
                return Err(denied("小帮手组件尚未解锁"));
            }
            if progress == AVAILABLE {
                let branch = row
                    .str("DefaultBranchId")
                    .ok_or_else(|| RuleError::internal("小帮手缺少默认配置"))?;
                state.set_value(
                    &[SAVE, "techTrees", &tech],
                    json!({"state": DONE, "branch": branch}),
                )?;
            }
        }
        Action::Choice { place, node, index } => {
            require_node(state, &group, package, now, &place, &node)?;
            select_choice(state, &group, &node, index)?;
        }
        Action::Event { place, node, event } => {
            read_event(
                state,
                package,
                &group,
                now,
                place.as_deref().filter(|id| !id.is_empty()),
                node.as_deref().filter(|id| !id.is_empty()),
                &event,
            )?;
        }
        Action::Branches { branches } => {
            let mut seen = BTreeSet::new();
            for branch in &branches {
                if !group.tech_trees.contains_key(branch.tech_tree_id.as_str())
                    || !seen.insert(branch.tech_tree_id.as_str())
                    || state.get_i64(&[SAVE, "techTrees", &branch.tech_tree_id, "state"])
                        != Some(DONE)
                    || (!branch.branch_id.is_empty()
                        && group
                            .branches
                            .get(branch.branch_id.as_str())
                            .and_then(|row| row.str("TechTreeId"))
                            != Some(branch.tech_tree_id.as_str()))
                {
                    return Err(denied("小帮手组件配置无效"));
                }
            }
            for branch in branches {
                state.set_value(
                    &[SAVE, "techTrees", &branch.tech_tree_id, "branch"],
                    json!(branch.branch_id),
                )?;
            }
        }
    }
    refresh_group(state, package, &group, now)?;
    if advances_medals && available(state, &group, now, false) && group.id != RETRO {
        crate::medal_progress::settle_deepsea_medals(state, package, now)?;
    }
    Ok(outcome)
}
