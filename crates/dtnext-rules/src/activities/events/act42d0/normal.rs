use super::{Activity, Battle, Finish, TYPE, rows};
use crate::RuleError;
use dtnext_data::Record;
use dtnext_state::PlayerState;
use serde_json::json;
use std::collections::BTreeSet;

fn sort_id(record: Record<'_>) -> i64 {
    record.i64("SortId").unwrap_or(0)
}

pub(super) fn areas(activity: Activity<'_>) -> Vec<(&str, Record<'_>)> {
    let mut areas: Vec<_> = activity.entries("AreaInfoData").collect();
    areas.sort_by_key(|(id, row)| (sort_id(*row), *id));
    areas
}

pub(super) fn open_area(
    state: &mut PlayerState,
    activity: Activity<'_>,
    area: &str,
) -> Result<bool, RuleError> {
    let path = ["activity", TYPE, activity.id, "areas", area];
    if state.contains(&path) {
        return Ok(false);
    }
    let stages = activity
        .entries("StageInfoData")
        .filter(|(_, row)| row.str("AreaId") == Some(area))
        .map(|(id, _)| (id.to_owned(), json!({"rating":0})))
        .collect::<serde_json::Map<_, _>>();
    state.set_value(&path, json!({"canUseBuff":false,"stages":stages}))?;
    Ok(true)
}

fn ratings<'a>(
    activity: Activity<'a>,
    stage_id: &str,
) -> impl Iterator<Item = Record<'a>> + use<'a> {
    rows(
        activity
            .entry("StageRatingInfoData", stage_id)
            .and_then(|row| row.list("MilestoneData")),
    )
}

fn rating_at_cost(activity: Activity<'_>, stage_id: &str, cost: i64) -> Option<i64> {
    ratings(activity, stage_id)
        .filter(|row| cost <= row.i64("CostUpLimit").unwrap_or(0))
        .filter_map(|row| row.i64("RatingLevel"))
        .max()
}

pub(super) fn start_rating(
    state: &mut PlayerState,
    activity: Activity<'_>,
    stage_id: &str,
    buffs: &[String],
    now: i64,
) -> Result<Option<i64>, RuleError> {
    let Some(area) = activity
        .entry("StageInfoData", stage_id)
        .and_then(|row| row.str("AreaId"))
    else {
        return Err(RuleError::bad_request("拟构战场关卡不存在"));
    };
    if !state.contains(&["activity", TYPE, activity.id, "areas", area])
        && !areas(activity)
            .first()
            .is_some_and(|(first, _)| *first == area)
    {
        return Ok(None);
    }
    if !buffs.is_empty()
        && !state
            .get(&["activity", TYPE, activity.id, "areas", area, "canUseBuff"])
            .is_some_and(|value| value.as_bool() == Some(true))
    {
        return Err(RuleError::bad_request("当前区域战备增益未解锁"));
    }
    let mut used = BTreeSet::new();
    let mut cost = 0i64;
    for id in buffs {
        let effect = activity
            .entry("EffectInfoData", id)
            .filter(|row| row.i64("UnlockTime").is_some_and(|time| now >= time))
            .ok_or_else(|| RuleError::bad_request("战备增益不存在或未开放"))?;
        let group = effect
            .str("EffectGroupId")
            .zip(effect.i64("Row"))
            .ok_or_else(|| RuleError::internal("战备增益缺少分组配置"))?;
        if !used.insert(group) {
            return Err(RuleError::bad_request("同一分支的战备增益不可叠加"));
        }
        cost = cost.saturating_add(effect.i64("Cost").unwrap_or(0));
    }
    rating_at_cost(activity, stage_id, cost)
        .map(Some)
        .ok_or_else(|| RuleError::bad_request("战备增益超出区域拟真度上限"))
}

fn improve_stage(
    state: &mut PlayerState,
    activity: Activity<'_>,
    area: &str,
    stage_id: &str,
    rating: i64,
) -> Result<i64, RuleError> {
    let path = [
        "activity",
        TYPE,
        activity.id,
        "areas",
        area,
        "stages",
        stage_id,
        "rating",
    ];
    let previous = state.get_i64(&path).unwrap_or(0);
    if rating <= previous {
        return Ok(0);
    }
    let points = ratings(activity, stage_id)
        .filter(|row| {
            row.i64("RatingLevel")
                .is_some_and(|level| (previous + 1..=rating).contains(&level))
        })
        .filter_map(|row| row.i64("MilestoneCount"))
        .sum();
    state.set_i64(&path, rating)?;
    Ok(points)
}

fn stage_order(activity: Activity<'_>, id: &str) -> Option<(i64, i64)> {
    let stage = activity.entry("StageInfoData", id)?;
    let area = activity.entry("AreaInfoData", stage.str("AreaId")?)?;
    Some((sort_id(area), sort_id(stage)))
}

pub(super) fn settle(
    state: &mut PlayerState,
    activity: Activity<'_>,
    battle: &Battle,
    passed: bool,
    outcome: &mut Finish,
) -> Result<(), RuleError> {
    let stage_id = battle.stage_id.as_str();
    let (area, stage) = activity
        .entry("StageInfoData", stage_id)
        .and_then(|stage| Some((stage.str("AreaId")?, stage)))
        .ok_or_else(|| RuleError::internal("开战关卡已从拟构战场配置移除"))?;
    outcome.buffs.clone_from(&battle.buffs);
    if !passed {
        let path = ["activity", TYPE, activity.id, "areas", area, "canUseBuff"];
        if state.set_value(&path, json!(true))? {
            outcome.push.push(
                json!({"path":"act42d0CanUseBuff","payload":{"actId":activity.id,"areaId":area}}),
            );
        }
        return Ok(());
    }

    outcome.rating = battle.rating;
    outcome.milestone_got = improve_stage(state, activity, area, stage_id, battle.rating)?;
    for (id, _) in activity
        .entries("StageInfoData")
        .filter(|(_, row)| row.str("AreaId") == Some(area) && sort_id(*row) < sort_id(stage))
    {
        if let Some(max) = rating_at_cost(activity, id, 0) {
            outcome.milestone_got += improve_stage(state, activity, area, id, max)?;
        }
    }

    let hardest_path = ["activity", TYPE, activity.id, "theHardestStage"];
    let hardest = state
        .get_str(&hardest_path)
        .and_then(|id| stage_order(activity, &id));
    if stage_order(activity, stage_id) > hardest {
        state.set_value(&hardest_path, json!(stage_id))?;
    }
    if battle.buffs.is_empty() && rating_at_cost(activity, stage_id, 0) == Some(battle.rating) {
        let areas = areas(activity);
        let next = areas
            .windows(2)
            .find(|pair| pair[0].0 == area && pair[0].1.str("NextAreaStage") == Some(stage_id));
        if let Some(next) = next.map(|pair| pair[1].0) {
            if open_area(state, activity, next)? {
                outcome.push.push(json!({"path":"act42d0UnlockNewArea","payload":{"actId":activity.id,"areaId":next}}));
            }
        }
    }
    Ok(())
}
