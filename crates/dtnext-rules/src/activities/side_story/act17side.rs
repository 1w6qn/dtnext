//! 「愚人号」的探索地图、审判庭纪要、宝箱与小帮手。

mod battle_rules;
pub(crate) use battle_rules::battle;
use battle_rules::content;

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::activities::shared::window::ActivityPeriod;
use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use serde::Deserialize;
use self::content::{Group, Source};
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{stage_cleared, stage_state};
use crate::grant::grant_rewards_with_chars;
use crate::PlayerEdit;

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

pub struct DeepSeaPlace {
    pub group_id: String,
    pub place_id: String,
}

pub struct DeepSeaNode {
    pub group_id: String,
    pub place_id: String,
    pub node_id: String,
}

pub struct DeepSeaStory {
    pub group_id: String,
    pub place_id: String,
    pub node_id: String,
    pub story_key: String,
}

pub struct DeepSeaTreasure {
    pub group_id: String,
    pub place_id: String,
    pub node_id: String,
    pub treasure_id: String,
}

pub struct DeepSeaTechTreeUnlock {
    pub group_id: String,
    pub place_id: String,
    pub node_id: String,
    pub tech_tree_id: String,
}

pub struct DeepSeaTechTreeActive {
    pub group_id: String,
    pub tech_tree_id: String,
}

pub struct DeepSeaChoice {
    pub group_id: String,
    pub place_id: String,
    pub node_id: String,
    pub choice_idx: usize,
}

pub struct DeepSeaEvent {
    pub group_id: String,
    pub place_id: Option<String>,
    pub node_id: Option<String>,
    pub event_id: String,
}

pub struct DeepSeaBranch {
    pub group_id: String,
    pub branches: Vec<TechBranch>,
}

#[derive(Default)]
pub struct Progress {
    pub push_message: Option<Vec<Value>>,
}

pub struct TreasureRewards {
    pub items: Vec<Value>,
}

pub(crate) fn is_stage(stage: &str) -> bool {
    stage.starts_with("act17side_")
}

pub(crate) fn compass_group(item: &str) -> Option<&'static str> {
    match item {
        ORIGINAL_COMPASS => Some(ORIGINAL),
        REISSUE_COMPASS => Some(REISSUE),
        _ => None,
    }
}

pub(crate) fn medal_group(package: &Package, now: i64) -> Option<&'static str> {
    [REISSUE, ORIGINAL]
        .into_iter()
        .find(|id| ActivityPeriod::Play.is_open(package, id, now))
}

pub(crate) fn grant_compass(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
    let group = some_or!(compass_group(&reward.id), return Ok(false));
    let shop = shop_id(group);
    ShopCoin::new(shop, ["activity", TYPE, group, "coin"])
        .credit_mirrors(state, reward.count)?;
    Ok(true)
}

fn shop_id(group: &str) -> &'static str {
    if group == ORIGINAL {
        ORIGINAL_SHOP
    } else {
        REISSUE_SHOP
    }
}

fn flag(state: &mut PlayerState, path: &[&str]) -> bool {
    match state.get(path) {
        Some(Value::Bool(value)) => value,
        Some(Value::Number(value)) => value.as_i64().unwrap_or(0) > 0,
        _ => false,
    }
}

fn step(state: &mut PlayerState, part: &str, id: &str) -> i64 {
    state.get_i64_or_zero(&[SAVE, part, id])
}

fn advance(state: &mut PlayerState, part: &str, id: &str, value: i64) -> RuleResult {
    if step(state, part, id) < value {
        state.set_i64(&[SAVE, part, id], value)?;
    }
    Ok(())
}

fn list_strings(list: Option<List<'_>>) -> impl Iterator<Item = &str> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.str(i)))
        .filter(|id| !id.is_empty())
}

fn options(row: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    row.list("OptionList")
        .into_iter()
        .flat_map(|list| list.records())
}

fn available(state: &mut PlayerState, group: &Group<'_>, now: i64, rewards: bool) -> bool {
    if !stage_cleared(state, "main_01-10") {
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
            .is_some_and(|stage| stage_cleared(state, stage));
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
        && group.zones[zone].nonempty_str("UnlockPlaceId")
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
                    .is_some_and(|stage| stage_cleared(state, stage))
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
        rule.nonempty_str("NodeId")
            .is_none_or(|id| cleared_node(state, group, id))
    };
    if let Some(rule) = incoming.next() {
        return ready(state, rule) || incoming.any(|rule| ready(state, rule));
    }
    // The last map tracks its exploration through choices at the same place.
    let Some((place, rank)) = row.str("PlaceId").zip(row.i64("SortId")) else { return false };
    let mut previous = None;
    for candidate in group.nodes.values().filter(|node| node.str("PlaceId") == Some(place)) {
        let Some(order) = candidate.i64("SortId") else { return false };
        if order < rank && previous.is_none_or(|(best, _)| order >= best) {
            previous = Some((order, candidate));
        }
    }
    if let Some((_, rule)) = previous {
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
    let Some(rank) = row.i64("SortId") else { return false };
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

fn place_zone<'a>(group: &Group<'a>, place: &str) -> RuleResult<&'a str> {
    group
        .places
        .get(place).and_then(|row| row.str("ZoneId")).or_bad_request("愚人号地点不存在")
}

fn require_node(
    state: &mut PlayerState,
    group: &Group<'_>,
    package: &Package,
    now: i64,
    place: &str,
    node: &str,
) -> RuleResult {
    let zone = place_zone(group, place)?;
    let row = group
        .nodes
        .get(node)
        .copied().filter(|row| row.str("PlaceId") == Some(place)).or_bad_request("愚人号节点与地点不匹配")?;
    if !zone_ready(state, group, package, now, zone)
        || step(state, "places", place) != DONE
        || !node_unlockable(state, group, node, row)
    {
        return Err(RuleError::bad_request("愚人号节点尚未解锁"));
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
    wanted: &[&str],
) -> Option<i64> {
    let period = medal_group(package, now)?;
    state.object_len(&[SAVE, "treasures"])?;
    let rows = content::treasure_rows(package, period)?;
    // 现行勋章清单用复刻 TreasureId。通过两期表中的同一 NodeId 对应到首开宝箱。
    let rerun = (period == ORIGINAL).then(|| content::treasure_rows(package, REISSUE)).flatten();
    let wanted: BTreeSet<_> = wanted.iter().copied().collect();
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
        && crate::activities::missions::deepsea_mission_ready(state, package, group.id, id)
}

fn missions_ready(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    row: Record<'_>,
) -> bool {
    list_strings(row.list("MissionIdList")).all(|id| mission_ready(state, package, group, id))
}

fn complete_node(state: &mut PlayerState, node: &str) -> RuleResult {
    advance(state, "nodes", node, DONE)
}

fn refresh_logs(state: &mut PlayerState, group: &Group<'_>) -> RuleResult {
    let mut chapters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (&id, row) in &group.archives {
        let chapter = some_or!(row.nonempty_str("ChapterId"), continue);
        let unlocked = match row.require_enum("UnlockCondition", "enum__Torappu_Act17sideData_ArchiveItemUnlockCondition")? {
            "NONE" => true,
            "STAGE" => stage_state(state, row.require_str("NodeId")?) >= row.require_enum_value("StageParam")?,
            "NODE" => cleared_node(state, group, row.require_str("NodeId")?),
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
) -> RuleResult {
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
        state.set_if_missing(&[SAVE, part], || json!({}))?;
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
        let place = some_or!(row.str("PlaceId"), continue);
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let group = some_or!(current_group(state, package, now)?, return Ok(()));
    crate::activities::missions::refresh_deepsea_missions(state, package, now, group.id)?;
    refresh_group(state, package, &group, now)
}

pub(crate) struct CheckedPermanentLayout {
    package: std::sync::Weak<Package>,
    partitions: [dtnext_state::PartitionStamp; 3],
    checked_at: i64,
}

impl CheckedPermanentLayout {
    const PARTITIONS: [&str; 3] = ["dungeon", "retro", SAVE];

    fn matches_layout(&self, state: &PlayerState) -> bool {
        Self::PARTITIONS
            .iter()
            .zip(&self.partitions)
            .all(|(key, old)| {
                state
                    .partition_stamp(key)
                    .is_some_and(|current| old.matches(&current))
            })
    }

    fn capture(
        state: &PlayerState,
        package: &std::sync::Arc<Package>,
        checked_at: i64,
    ) -> Option<Self> {
        let [dungeon, retro, sea] = Self::PARTITIONS.map(|key| state.partition_stamp(key));
        Some(Self {
            package: std::sync::Arc::downgrade(package),
            partitions: [dungeon?, retro?, sea?],
            checked_at,
        })
    }
}

pub(crate) fn refresh_checked(
    state: &mut PlayerState,
    package: &std::sync::Arc<Package>,
    now: i64,
    checked: &mut Option<std::sync::Arc<CheckedPermanentLayout>>,
) -> RuleResult {
    // Permanent zones have no closing clock. Their entry gates, stage/node progress,
    // choices and log projection read these three public partitions only. Live editions
    // and rollback take the full path; missions (including private counters) always run.
    let same = checked.as_ref().filter(|old| {
        now >= old.checked_at
            && old.package.as_ptr() == std::sync::Arc::as_ptr(package)
            && old.matches_layout(state)
            && medal_group(package, now).is_none()
    });
    let missions_done = same.is_some();
    if let Some(old) = same {
        crate::activities::missions::refresh_deepsea_missions(state, package, now, RETRO)?;
        if old.matches_layout(state) {
            return Ok(());
        }
    }
    *checked = None;
    let Some(group) = current_group(state, package, now)? else {
        return Ok(());
    };
    if !missions_done || group.id != RETRO {
        crate::activities::missions::refresh_deepsea_missions(state, package, now, group.id)?;
    }
    let before = state.version();
    refresh_group(state, package, &group, now)?;
    if group.id == RETRO && state.version() == before {
        *checked = CheckedPermanentLayout::capture(state, package, now).map(std::sync::Arc::new);
    }
    Ok(())
}

fn current_group<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
) -> RuleResult<Option<Group<'a>>> {
    if !stage_cleared(state, "main_01-10") {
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

fn select_choice(state: &mut PlayerState, group: &Group<'_>, node: &str, index: usize) -> RuleResult {
    let row = *group
        .choices
        .get(node).or_bad_request("愚人号抉择不存在")?;
    let options: Vec<_> = options(row).collect();
    let option = options.get(index).or_bad_request("愚人号抉择选项不存在")?;
    RuleError::reject_if(!choice_open(state, *option), "愚人号抉择选项尚未解锁")?;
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
        return Err(RuleError::bad_request("愚人号抉择已完成"));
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
) -> RuleResult {
    RuleError::reject_if(!group.events.contains_key(event), "愚人号事件不存在")?;
    if step(state, "events", event) >= READ {
        return Ok(());
    }
    if let Some(place) = place {
        let zone = place_zone(group, place)?;
        if !zone_ready(state, group, package, now, zone) || step(state, "places", place) != DONE {
            return Err(RuleError::bad_request("愚人号事件的地点尚未发现"));
        }
        if group.places[place].str("LockEventId") == Some(event) {
            return advance(state, "events", event, READ);
        }
    }
    for (&id, row) in &group.nodes {
        let home = some_or!(row.str("PlaceId"), continue);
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
    Err(RuleError::bad_request("愚人号事件尚不可阅读"))
}

pub(crate) fn convert_repeat_reward(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    let unchanged = || Ok(vec![reward.clone()]);
    if activity_id != REISSUE || !matches!(reward.item_type.as_str(), "FURN" | "CHAR_SKIN") {
        return unchanged();
    }
    let Some(list) = package
        .record("replicate_table", "Replications", activity_id)
        .and_then(|row| row.list("ReplicateList"))
    else {
        return unchanged();
    };
    let Some((item, entry)) = list.records()
        .find_map(|entry| {
            let item = entry.table("Item")?;
            (item.str("Id") == Some(reward.id.as_str())).then_some((item, entry))
        })
    else {
        return unchanged();
    };
    let owned = if reward.item_type == "FURN" {
        state.get_i64_or_zero(&["building", "furniture", &reward.id, "count"])
    } else {
        i64::from(flag(state, &["skin", "characterSkins", &reward.id]))
    };
    let missing = item.require_i64("Count")?
        .saturating_sub(owned)
        .clamp(0, reward.count);
    let token = entry.table("ReplicateTokenItem").or_internal("愚人号复刻兑换物缺失")?;
    let mut token = RewardBundle::from_record(package, token)?;
    token.count = token.count.saturating_mul(reward.count - missing);
    Ok([
        RewardBundle::new(&reward.id, missing, &reward.item_type),
        token,
    ]
    .into_iter()
    .filter(|reward| reward.count > 0)
    .collect())
}

fn open_treasure(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group: &Group<'_>,
    place: &str,
    node: &str,
    treasure: &str,
) -> RuleResult<Vec<Value>> {
    let row = *group.treasures.get(node).or_bad_request("愚人号宝箱与节点不匹配")?;
    let treasure = Treasure::from_row(group.id, row)
        .filter(|entry| entry.id == treasure).or_bad_request("愚人号宝箱与节点不匹配")?;
    RuleError::reject_if(group.nodes.get(node).and_then(|row| row.str("PlaceId")) != Some(place), "愚人号宝箱与地点不匹配")?;
    if treasure.opened(state) {
        return Ok(Vec::new());
    }
    RuleError::reject_if(!missions_ready(state, package, group, row), "愚人号宝箱任务尚未完成")?;
    if matches!(group.source, Source::Activity { end, .. } if now > end) {
        if step(state, "places", place) != DONE || step(state, "nodes", node) < AVAILABLE {
            return Err(RuleError::bad_request("愚人号宝箱尚未发现"));
        }
    } else {
        require_node(state, group, package, now, place, node)?;
    }
    let mut rewards = Vec::new();
    if matches!(group.source, Source::Activity { .. }) {
        let list = row.list("RewardList").or_internal("愚人号宝箱缺少奖励")?;
        for reward in RewardBundle::from_list(package, list)? {
            rewards.extend(convert_repeat_reward(state, package, group.id, &reward)?);
        }
    }
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    for item in &granted.items {
        crate::activities::missions::on_deepsea_coin_gain(state, package, now, group.id, &item.id, item.count)?;
    }
    advance(state, "treasures", treasure.id, READ)?;
    complete_node(state, node)?;
    Ok(granted.reward_items)
}

enum Update {
    Explore,
    ActivateTech,
    OpenTreasure,
}

fn update<T>(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    group_id: &str,
    kind: Update,
    apply: impl FnOnce(&mut PlayerState, &Group<'_>) -> RuleResult<T>,
) -> RuleResult<T> {
    let state = player.state;
    let group = Group::load(package, group_id)?.or_bad_request("愚人号入口不存在")?;
    if !available(state, &group, now, matches!(kind, Update::OpenTreasure))
        || (matches!(group.source, Source::Retro { .. })
            && Group::load(package, REISSUE)?
                .is_some_and(|rerun| available(state, &rerun, now, false)))
    {
        return Err(RuleError::bad_request("愚人号入口未开放"));
    }
    refresh_group(state, package, &group, now)?;
    let result = apply(state, &group)?;
    refresh_group(state, package, &group, now)?;
    if matches!(kind, Update::OpenTreasure | Update::ActivateTech)
        && available(state, &group, now, false)
        && group.id != RETRO
    {
        settle_activity_medals(state, package, now, ActivityScope::DeepSea)?;
    }
    Ok(result)
}

pub fn deep_sea_place(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaPlace,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        let place = &command.place_id;
        let zone = place_zone(group, place)?;
        if !zone_ready(state, group, package, now, zone) || step(state, "places", place) < AVAILABLE {
            return Err(RuleError::bad_request("愚人号地点尚不可探索"));
        }
        advance(state, "places", place, DONE)?;
        Ok(Progress::default())
    })
}

pub fn deep_sea_node(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaNode,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        let node = command.node_id.as_str();
        require_node(state, group, package, now, &command.place_id, node)?;
        let landmark = group.landmarks.get(node);
        let push_message = landmark
            .filter(|_| step(state, "nodes", node) < DONE)
            .and_then(|row| row.str("LandmarkId"))
            .map(|id| vec![json!({"path": "deepSeaLandmark", "payload": {"landmarkId": id}})]);
        if landmark.is_some()
            || group.nodes[node].i64("NodeType") == Some(ENDING)
            || cleared_node(state, group, node)
        {
            complete_node(state, node)?;
        }
        Ok(Progress { push_message })
    })
}

pub fn deep_sea_story(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaStory,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        let node = command.node_id.as_str();
        require_node(state, group, package, now, &command.place_id, node)?;
        if group.stories.get(node).and_then(|row| row.str("StoryKey")) != Some(command.story_key.as_str()) {
            return Err(RuleError::bad_request("愚人号剧情与节点不匹配"));
        }
        advance(state, "stories", &command.story_key, READ)?;
        complete_node(state, node)?;
        Ok(Progress::default())
    })
}

pub fn deep_sea_treasure(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaTreasure,
) -> RuleResult<TreasureRewards> {
    update(player, package, now, &command.group_id, Update::OpenTreasure, |state, group| {
        let items = open_treasure(
            state, package, now, group, &command.place_id, &command.node_id, &command.treasure_id,
        )?;
        Ok(TreasureRewards { items })
    })
}

pub fn deep_sea_tech_tree_unlock(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaTechTreeUnlock,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        let node = command.node_id.as_str();
        let tech = command.tech_tree_id.as_str();
        require_node(state, group, package, now, &command.place_id, node)?;
        let row = *group.tech_nodes.get(node)
            .filter(|row| row.str("TechTreeId") == Some(tech))
            .or_bad_request("小帮手组件与节点不匹配")?;
        if step(state, "events", group.tech_tree_unlock_event) < READ
            || !missions_ready(state, package, group, row)
        {
            return Err(RuleError::bad_request("小帮手组件尚未解锁"));
        }
        if state.get_i64_or_zero(&[SAVE, "techTrees", tech, "state"]) == 0 {
            state.set_value(
                &[SAVE, "techTrees", tech],
                json!({"state": AVAILABLE, "branch": ""}),
            )?;
        }
        complete_node(state, node)?;
        Ok(Progress::default())
    })
}

pub fn deep_sea_tech_tree_active(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaTechTreeActive,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::ActivateTech, |state, group| {
        let tech = command.tech_tree_id.as_str();
        let row = group.tech_trees.get(tech).or_bad_request("小帮手组件不存在")?;
        let progress = state.get_i64_or_zero(&[SAVE, "techTrees", tech, "state"]);
        RuleError::reject_if(progress < AVAILABLE, "小帮手组件尚未解锁")?;
        if progress == AVAILABLE {
            let branch = row.str("DefaultBranchId").or_internal("小帮手缺少默认配置")?;
            state.set_value(
                &[SAVE, "techTrees", tech],
                json!({"state": DONE, "branch": branch}),
            )?;
        }
        Ok(Progress::default())
    })
}

pub fn deep_sea_choice(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaChoice,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        require_node(state, group, package, now, &command.place_id, &command.node_id)?;
        select_choice(state, group, &command.node_id, command.choice_idx)?;
        Ok(Progress::default())
    })
}

pub fn deep_sea_event(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaEvent,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        read_event(
            state,
            package,
            group,
            now,
            command.place_id.as_deref().filter(|id| !id.is_empty()),
            command.node_id.as_deref().filter(|id| !id.is_empty()),
            &command.event_id,
        )?;
        Ok(Progress::default())
    })
}

pub fn deep_sea_branch(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DeepSeaBranch,
) -> RuleResult<Progress> {
    update(player, package, now, &command.group_id, Update::Explore, |state, group| {
        let mut seen = BTreeSet::new();
        for branch in &command.branches {
            let tech = branch.tech_tree_id.as_str();
            if !group.tech_trees.contains_key(tech)
                || !seen.insert(tech)
                || state.get_i64(&[SAVE, "techTrees", tech, "state"]) != Some(DONE)
                || (!branch.branch_id.is_empty()
                    && group.branches.get(branch.branch_id.as_str())
                        .and_then(|row| row.str("TechTreeId")) != Some(tech))
            {
                return Err(RuleError::bad_request("小帮手组件配置无效"));
            }
        }
        for branch in command.branches {
            state.set_value(
                &[SAVE, "techTrees", &branch.tech_tree_id, "branch"],
                json!(branch.branch_id),
            )?;
        }
        Ok(Progress::default())
    })
}

pub(crate) use battle_rules::mission_rules;
