//! 「愚人号」的探索地图、审判庭纪要、宝箱与小帮手。

pub(crate) mod battle;
mod content;
mod events;
pub(crate) mod mission_rules;
mod nodes;
mod refresh;

use events::{open_treasure, read_event, select_choice};
use nodes::{cleared_node, node_unlockable, place_zone, require_node, zone_ready};
use refresh::{complete_node, missions_ready, refresh_group};
pub use refresh::refresh;
pub(crate) use refresh::{CheckedPermanentLayout, refresh_checked};

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::activities::shared::window::ActivityPeriod;
use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use serde::Deserialize;
use self::content::{Group, Source};
use crate::activities::shared::currency::ShopCoin;
use dtnext_rules_core::activity::{main_entry_cleared, retro::block_open, stage_cleared, stage_state};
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

crate::activities::shared::side_story::story_stages! {
    "act17side_", RETRO;
    active: medal_group,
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
    if !main_entry_cleared(state) {
        return false;
    }
    match group.source {
        Source::Activity {
            start,
            end,
            reward_end,
        } => (start..=if rewards { reward_end } else { end }).contains(&now),
        Source::Retro { start } => {
            now >= start && block_open(state, group.id)
        }
    }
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

fn current_group<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
) -> RuleResult<Option<Group<'a>>> {
    if !main_entry_cleared(state) {
        return Ok(None);
    }
    if let Some(id) = medal_group(package, now) {
        return Group::load(package, id);
    }
    if !block_open(state, RETRO) {
        return Ok(None);
    }
    Ok(Group::load(package, RETRO)?.filter(|group| available(state, group, now, false)))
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
