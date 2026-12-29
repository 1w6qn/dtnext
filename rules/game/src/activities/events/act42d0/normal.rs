use super::{Activity, Battle, Finish, TYPE, rows};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeSet;

pub(super) fn areas(activity: Activity<'_>) -> RuleResult<Vec<(&str, Record<'_>)>> {
    let mut areas = activity.entries("AreaInfoData")
        .map(|(id, row)| Ok((row.require_i64("SortId")?, id, row)))
        .collect::<RuleResult<Vec<_>>>()?;
    areas.sort_by_key(|(sort, id, _)| (*sort, *id));
    Ok(areas.into_iter().map(|(_, id, row)| (id, row)).collect())
}

pub(super) fn open_area(
    state: &mut PlayerState,
    activity: Activity<'_>,
    area: &str,
) -> RuleResult<bool> {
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

fn rating_at_cost(activity: Activity<'_>, stage_id: &str, cost: i64) -> RuleResult<Option<i64>> {
    let mut best = None;
    for row in ratings(activity, stage_id) {
        if cost <= row.require_i64("CostUpLimit")? {
            best = best.max(Some(row.require_i64("RatingLevel")?));
        }
    }
    Ok(best)
}

pub(super) fn start_rating(
    state: &mut PlayerState,
    activity: Activity<'_>,
    stage_id: &str,
    buffs: &[String],
    now: i64,
) -> RuleResult<Option<i64>> {
    let area = activity
        .entry("StageInfoData", stage_id)
        .and_then(|row| row.str("AreaId")).or_bad_request("拟构战场关卡不存在")?;
    if !state.contains(&["activity", TYPE, activity.id, "areas", area])
        && !areas(activity)?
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
            .or_bad_request("战备增益不存在或未开放")?;
        let group = effect.str("EffectGroupId").zip(effect.i64("Row")).or_internal("战备增益缺少分组配置")?;
        RuleError::reject_if(!used.insert(group), "同一分支的战备增益不可叠加")?;
        cost = cost.saturating_add(effect.require_i64("Cost")?);
    }
    rating_at_cost(activity, stage_id, cost)?.map(Some).or_bad_request("战备增益超出区域拟真度上限")
}

fn improve_stage(
    state: &mut PlayerState,
    activity: Activity<'_>,
    area: &str,
    stage_id: &str,
    rating: i64,
) -> RuleResult<i64> {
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
    let previous = state.get_i64_or_zero(&path);
    if rating <= previous {
        return Ok(0);
    }
    let mut points = 0;
    for row in ratings(activity, stage_id) {
        if (previous + 1..=rating).contains(&row.require_i64("RatingLevel")?) {
            points += row.require_i64("MilestoneCount")?;
        }
    }
    state.set_i64(&path, rating)?;
    Ok(points)
}

fn stage_order(activity: Activity<'_>, id: &str) -> Option<(i64, i64)> {
    let stage = activity.entry("StageInfoData", id)?;
    let area = activity.entry("AreaInfoData", stage.str("AreaId")?)?;
    Some((area.i64("SortId")?, stage.i64("SortId")?))
}

pub(super) fn settle(
    state: &mut PlayerState,
    activity: Activity<'_>,
    battle: &Battle,
    passed: bool,
    outcome: &mut Finish,
) -> RuleResult {
    let stage_id = battle.stage_id.as_str();
    let (area, stage) = activity
        .entry("StageInfoData", stage_id)
        .and_then(|stage| Some((stage.str("AreaId")?, stage))).or_internal("开战关卡已从拟构战场配置移除")?;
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
    let order = stage.require_i64("SortId")?;
    for (id, row) in activity.entries("StageInfoData") {
        if row.require_str("AreaId")? != area || row.require_i64("SortId")? >= order {
            continue;
        }
        if let Some(max) = rating_at_cost(activity, id, 0)? {
            outcome.milestone_got += improve_stage(state, activity, area, id, max)?;
        }
    }

    let hardest_path = ["activity", TYPE, activity.id, "theHardestStage"];
    let hardest = state
        .get_str(&hardest_path)
        .and_then(|id| stage_order(activity, &id));
    let order = stage_order(activity, stage_id).or_internal("拟构战场关卡顺序无效")?;
    if Some(order) > hardest {
        state.set_value(&hardest_path, json!(stage_id))?;
    }
    if battle.buffs.is_empty() && rating_at_cost(activity, stage_id, 0)? == Some(battle.rating) {
        let areas = areas(activity)?;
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
