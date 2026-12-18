use dtnext_data::Package;
use dtnext_rules_core::reward::{GrantedItem, RewardBundle};
use dtnext_state::{DungeonStageField, PlayerState};
use serde_json::{json, Value};

use dtnext_rules_core::stage::{COMPLETE_STATE, StandardBattleStage};
use crate::activities::shared::rewards::ActivityRewards;
use crate::RuleError;

use super::content::{self, DropKind, RERUN, TYPE};
use super::{entered, initialize, is_stage, meal_digested, unlocked_activity, COLLAB_SEQUEL, EXT};

#[derive(Debug, Clone, Default)]
pub struct BattleRewards {
    pub regular: Vec<GrantedItem>,
    pub first: Vec<GrantedItem>,
    pub meal: Vec<GrantedItem>,
    pub unlocked_tools: Vec<String>,
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !is_stage(stage) {
        return None;
    }
    Some(
        content::active(package, stage, now)
            .and_then(|id| content::stage_open(package, id, stage, now))
            .unwrap_or(false),
    )
}

pub(crate) fn stage_available(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
) -> bool {
    if !is_stage(&stage.stage_id) {
        return true;
    }
    let Some(id) = content::active(package, &stage.stage_id, now) else {
        return false;
    };
    entered(state)
        && state
            .get(&["activity", TYPE, id, "globalBan"])
            .is_none_or(|value| value.as_bool() != Some(true))
}

pub(crate) fn stage_item_unlocked(state: &mut PlayerState, package: &Package, stage: &str) -> bool {
    !stage.starts_with("act50side_")
        || content::stage_unlock_item(package, COLLAB_SEQUEL, stage).is_none_or(|item| {
            state.contains(&["activity", TYPE, COLLAB_SEQUEL, "unlockItemMap", item])
        })
}

pub fn check_battle_start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    stage: &str,
    replay: bool,
) -> Result<(), RuleError> {
    if !is_stage(stage)
        || content::active(package, stage, now) != Some(id)
        || content::stage_open(package, id, stage, now) != Some(true)
    {
        return Err(RuleError::bad_request("关卡不属于当前开放的狩猎活动"));
    }
    let activity = unlocked_activity(state, package, id, now, false)?;
    if let Some(item) = activity.stage_unlock_items.get(stage) {
        if !state.contains(&["activity", TYPE, id, "unlockItemMap", item]) {
            return Err(RuleError::bad_request("尚未获得关卡解锁道具"));
        }
    }
    if replay {
        let stored = state.get_str(&["dnExt", EXT, "replay", stage, "activityId"]);
        if state
            .get_i64(&["dungeon", "stages", stage, "hasBattleReplay"])
            .unwrap_or_default()
            == 0
            || (rerun_invalidates_replay(id, stage) && stored.as_deref() != Some(id))
        {
            return Err(RuleError::bad_request("此关卡当前没有可用的代理记录"));
        }
    }
    Ok(())
}

pub fn prepare_battle(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    stage: &str,
    replay: bool,
) -> Result<(), RuleError> {
    let activity = content::load(package, id)?;
    let tools: Vec<_> = if activity.cannot_use_tools.contains(stage) {
        Vec::new()
    } else if replay {
        state
            .get(&["dnExt", EXT, "replay", stage, "tools"])
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    } else {
        let mut equipped: Vec<_> = activity
            .tools
            .iter()
            .filter(|(&tool, _)| state.get_i64(&["activity", TYPE, id, "tool", tool]) == Some(2))
            .collect();
        equipped.sort_unstable_by_key(|(&tool, data)| (data.sort_id, tool));
        equipped
            .into_iter()
            .map(|(&tool, _)| tool.to_owned())
            .collect()
    };
    state.set_value(
        &["dnExt", "battle", "pendingBattle", "act24side"],
        json!({
            "activityId": id,
            "tools": tools,
        }),
    )?;
    Ok(())
}

pub(crate) fn record_replay(
    state: &mut PlayerState,
    stage: &str,
    pending: &Value,
) -> Result<(), RuleError> {
    if let Some(config) = pending.get("act24side") {
        state.set_value(&["dnExt", EXT, "replay", stage], config.clone())?;
    }
    Ok(())
}

fn rerun_invalidates_replay(id: &str, stage: &str) -> bool {
    id == RERUN && (stage.starts_with("act24side_ex") || stage == "act24side_s01")
}

pub(super) fn refresh_replays(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    if id != RERUN {
        return Ok(());
    }
    let marker = ["dnExt", EXT, id, "replayReset"];
    if state.get_i64(&marker) == Some(1) {
        return Ok(());
    }
    for stage in state
        .object_keys(&["dungeon", "stages"])
        .unwrap_or_default()
    {
        if rerun_invalidates_replay(id, &stage)
            && state
                .get_i64(&["dungeon", "stages", &stage, "hasBattleReplay"])
                .unwrap_or_default()
                > 0
            && state
                .get_str(&["dnExt", EXT, "replay", &stage, "activityId"])
                .as_deref()
                != Some(id)
        {
            state.set_dungeon_stage(&stage, DungeonStageField::HasBattleReplay, 0)?;
        }
    }
    state.set_i64(&marker, 1)?;
    Ok(())
}

pub(crate) struct Battle<'a> {
    pub id: &'a str,
    pub started: i64,
    pub now: i64,
    pub stage: &'a str,
    pub battle_id: &'a str,
    pub rank: i64,
    pub first_clear: bool,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
}

pub(crate) fn finish_battle(
    state: &mut PlayerState,
    package: &Package,
    battle: &Battle<'_>,
) -> Result<BattleRewards, RuleError> {
    let mut rewards = BattleRewards::default();
    if battle.rank < 2 {
        return Ok(rewards);
    }
    let activity = content::load(package, battle.id)?;
    rewards.unlocked_tools = activity
        .tools
        .iter()
        .filter(|(&tool, data)| {
            data.stage_id == Some(battle.stage)
                && state
                    .get_i64(&["activity", TYPE, battle.id, "tool", tool])
                    .unwrap_or_default()
                    == 0
        })
        .map(|(&tool, _)| tool.to_owned())
        .collect();
    initialize(state, battle.id, &activity, battle.now)?;
    let mut regular = Vec::new();
    let mut first = Vec::new();
    let mut meal = Vec::new();
    if let Some(entries) = activity.stage_drops.get(battle.stage) {
        if battle.rank == COMPLETE_STATE {
            regular = super::drops::regular(package, battle.stage, battle.battle_id, entries);
        }
        if battle.first_clear {
            first.extend(
                entries
                    .iter()
                    .filter(|entry| entry.kind == DropKind::Complete)
                    .map(|entry| {
                        RewardBundle::new(entry.id, super::drops::first_count(battle.stage), entry.item_type)
                    }),
            );
        }
    }
    if !activity.cannot_use_tools.contains(battle.stage) && !meal_digested(state, battle.id) {
        if let Some(option) = state
            .get_str(&["activity", TYPE, battle.id, "meal", "id"])
            .and_then(|id| activity.meals.get(id.as_str()))
        {
            meal.push(option.reward.clone());
            state.set_value(
                &["activity", TYPE, battle.id, "meal", "digested"],
                json!(true),
            )?;
        }
    }
    rewards.regular = state.grant_rewards(package, battle.now, &regular)?;
    rewards.first = state.grant_rewards(package, battle.now, &first)?;
    rewards.meal = state.grant_rewards(package, battle.now, &meal)?;
    crate::activities::missions::record_act24side_battle(state, package, battle)?;
    Ok(rewards)
}
