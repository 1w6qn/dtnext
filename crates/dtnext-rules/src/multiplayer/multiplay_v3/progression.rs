use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{grant::grant_rewards_with_chars, GrantedItem, RuleError};

use super::{FAMILY, Season, number};

pub(super) fn rewards(value: &Value) -> Result<Vec<RewardBundle>, RuleError> {
    serde_json::from_value(value.clone())
        .map_err(|err| RuleError::internal(format!("无效的促融共竞奖励配置: {err}")))
}

pub(super) fn items(rewards: &[RewardBundle]) -> Value {
    json!(
        rewards
            .iter()
            .map(|item| json!({"id":item.id,"type":item.item_type,"count":item.count}))
            .collect::<Vec<_>>()
    )
}

pub(super) fn add_stat(
    state: &mut PlayerState,
    id: &str,
    stat: &str,
    baseline: i64,
    increment: i64,
) -> Result<(), RuleError> {
    if increment > 0 {
        let path = ["dnExt", "teamQuestStats", id, stat];
        let previous = state.get_i64(&path).unwrap_or(0).max(baseline);
        state.set_i64(&path, previous.saturating_add(increment))?;
    }
    Ok(())
}

pub(super) fn add_points(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    now: i64,
    points: i64,
) -> Result<(i64, Vec<GrantedItem>), RuleError> {
    let milestones = season.data["MilestoneList"]
        .as_array()
        .ok_or_else(|| RuleError::internal("缺少促融共竞热度里程碑"))?;
    let rows: Vec<_> = milestones
        .iter()
        .filter(|row| number(row, "AvailTime") <= now)
        .collect();
    let cap = rows
        .iter()
        .map(|row| number(row, "NeedPointCnt"))
        .max()
        .unwrap_or(0);
    let path = ["activity", FAMILY, season.id.as_str(), "milestone", "point"];
    let old = state.get_i64(&path).unwrap_or(0);
    let point = old.saturating_add(points.max(0)).min(cap).max(old);
    let got_path = [path[0], path[1], path[2], path[3], "got"];
    let mut got = state
        .get(&got_path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut rewards = Vec::new();
    for row in rows {
        let Some(id) = row["Id"].as_str() else {
            continue;
        };
        if number(row, "NeedPointCnt") > point || got.iter().any(|entry| entry == id) {
            continue;
        }
        rewards.extend(rewards_from_bundle(&row["RewardItem"])?);
        got.push(json!(id));
    }
    if rewards.iter().any(|item| {
        item.item_type == "ACTIVITY_ITEM"
            && item
                .id
                .strip_suffix("_token_cap")
                .is_some_and(|id| super::is_activity(package, id))
    }) {
        return Err(RuleError::internal("促融共竞热度里程碑存在循环奖励"));
    }
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    state.set_i64(&path, point)?;
    state.set_value(&got_path, json!(got))?;
    Ok((point - old, granted.items))
}

fn rewards_from_bundle(bundle: &Value) -> Result<Option<RewardBundle>, RuleError> {
    if bundle.is_null() {
        return Ok(None);
    }
    serde_json::from_value(bundle.clone())
        .map(Some)
        .map_err(|err| RuleError::internal(format!("无效的促融共竞里程碑奖励: {err}")))
}

pub(super) fn battle_rewards(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    now: i64,
    difficulty: &str,
    stars: i64,
) -> Result<Value, RuleError> {
    if difficulty == "TRAINING" || stars == 0 {
        return Ok(json!({"item":[],"milestoneAdd":0,"gainDailyReward":false}));
    }
    let row = season.data["DiffStarRewardDict"][difficulty]["StarRewardDatas"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| number(row, "StarNum") == stars)
        .ok_or_else(|| RuleError::internal("缺少促融共竞成绩奖励"))?;
    let constants = &season.data["ConstData"];
    let token = super::string(constants, "MilestoneId")?;
    let mut bundles = rewards(&row["Rewards"])?;
    let process_path = ["activity", FAMILY, season.id.as_str(), "daily", "process"];
    let state_path = [
        process_path[0],
        process_path[1],
        process_path[2],
        process_path[3],
        "state",
    ];
    let threshold = number(constants, "DailyMissionParam");
    let mut gain_daily = false;
    if threshold > 0 && state.get_i64(&state_path).unwrap_or(0) == 0 {
        let progress = state
            .get_i64(&process_path)
            .unwrap_or(0)
            .saturating_add(number(row, "DailyMissionPoint"))
            .min(threshold);
        state.set_i64(&process_path, progress)?;
        if progress >= threshold {
            gain_daily = true;
            bundles.extend(rewards_from_bundle(&constants["DailyMissionRewardItem"])?);
            state.set_i64(&state_path, 1)?;
        }
    }
    let mut points: i64 = 0;
    bundles.retain(|reward| {
        if reward.item_type == "ACTIVITY_ITEM" && reward.id == token {
            points = points.saturating_add(reward.count);
            false
        } else {
            true
        }
    });
    let mut granted = grant_rewards_with_chars(state, package, now, &bundles)?.items;
    let (increase, milestone_rewards) = add_points(state, package, season, now, points)?;
    dtnext_rules_core::reward::merge_items(&mut granted, milestone_rewards);
    Ok(
        json!({"item":granted.iter().map(GrantedItem::to_json).collect::<Vec<_>>(),"milestoneAdd":increase,"gainDailyReward":gain_daily}),
    )
}

pub(super) fn buff_stars(
    state: &mut PlayerState,
    season: &Season,
    stars: i64,
) -> Result<(), RuleError> {
    let id = season.id.as_str();
    let star_path = ["activity", FAMILY, id, "troop", "buff", "star"];
    let coin_path = [
        star_path[0],
        star_path[1],
        star_path[2],
        star_path[3],
        star_path[4],
        "coin",
    ];
    let unlock_path = [
        star_path[0],
        star_path[1],
        star_path[2],
        star_path[3],
        star_path[4],
        "unlock",
    ];
    let effect_count = season.data["SquadEffectList"]
        .as_array()
        .map_or(0, Vec::len) as i64;
    let unlocked = state
        .get(&unlock_path)
        .and_then(|value| value.as_array().map(Vec::len))
        .unwrap_or(0) as i64;
    let coin = state.get_i64(&coin_path).unwrap_or(0).max(0);
    let required = number(&season.data["ConstData"], "RequireStarsPerBuffKey");
    let capacity = (effect_count - unlocked - coin).max(0);
    if required > 0 && stars > 0 && capacity > 0 {
        let sum = state
            .get_i64(&star_path)
            .unwrap_or(0)
            .max(0)
            .saturating_add(stars);
        let earned = (sum / required).min(capacity);
        state.set_i64(&coin_path, coin + earned)?;
        state.set_i64(
            &star_path,
            if earned == capacity {
                0
            } else {
                sum % required
            },
        )?;
    }
    Ok(())
}

pub(super) fn medals(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    crate::medal_progress::settle_multiplay_v3_medals(
        state,
        package,
        now,
        &season.id,
        season.medal_group.as_deref(),
    )
}

pub(super) fn event_count(events: &Value, event: &str) -> i64 {
    events
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| {
            key.as_str() == event
                || key
                    .strip_prefix("SIMPLE,")
                    .and_then(|key| key.rsplit(',').next())
                    == Some(event)
        })
        .map(|(_, value)| dtnext_rules_core::medal::stat_number(Some(value)).max(0))
        .fold(0, i64::saturating_add)
}
