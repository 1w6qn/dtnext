use super::{Activity, Battle, Finish, TYPE, rows};
use crate::RuleError;
use dtnext_data::Record;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

const MISSION_DONE: i64 = 1;

pub(super) fn open_stage<'a>(
    activity: Activity<'a>,
    stage_id: &str,
    now: i64,
) -> Option<Record<'a>> {
    let stage = activity.entry("ChallengeInfoData", stage_id)?;
    (stage.i64("StartTs")?..=stage.i64("EndTs")?)
        .contains(&now)
        .then_some(stage)
}

fn missions(stage: Record<'_>) -> impl Iterator<Item = (&str, i64, i64)> {
    rows(stage.list("ChallengeMissionData")).filter_map(|row| {
        Some((
            row.str("MissionId")?,
            row.i64("SortId")?,
            row.i64("MilestoneCount")?,
        ))
    })
}

pub(super) fn refresh(
    state: &mut PlayerState,
    activity: Activity<'_>,
    now: i64,
) -> Result<(), RuleError> {
    for (id, stage) in activity.entries("ChallengeInfoData") {
        if now < stage.i64("StartTs").unwrap_or(i64::MAX) {
            continue;
        }
        let path = ["activity", TYPE, activity.id, "spStages", id];
        if !state.contains(&path) {
            let missions = missions(stage)
                .map(|(mission, _, _)| {
                    (mission.to_owned(), json!({"target":1,"value":0,"state":0}))
                })
                .collect::<serde_json::Map<_, _>>();
            state.set_value(&path, json!({"missions":missions}))?;
        }
    }
    Ok(())
}

pub(super) fn completed_stages(state: &mut PlayerState, activity: Activity<'_>) -> i64 {
    activity
        .entries("ChallengeInfoData")
        .filter(|(stage_id, stage)| {
            let mut tasks = missions(*stage).peekable();
            tasks.peek().is_some()
                && tasks.all(|(mission, _, _)| {
                    state
                        .get_i64(&[
                            "activity",
                            TYPE,
                            activity.id,
                            "spStages",
                            stage_id,
                            "missions",
                            mission,
                            "state",
                        ])
                        .is_some_and(|status| status > 0)
                })
        })
        .count() as i64
}

fn reported_waves(report: &Value, total: i64) -> Option<i64> {
    let stats = report
        .pointer("/battleData/stats/extraBattleInfo")?
        .as_object()?;
    stats
        .iter()
        .filter_map(|(key, value)| {
            let mut fields = key.split(',');
            if fields.next()? != "DETAILED" {
                return None;
            }
            let progress = fields.next()?.parse::<i64>().ok()?;
            let reported_total = fields.next()?.parse::<i64>().ok()?;
            (fields.next()? == "strife_finish_wave"
                && fields.next().is_none()
                && reported_total == total
                && (0..=total).contains(&progress)
                && dtnext_rules_core::medal::stat_number(Some(value)) > 0)
                .then_some(progress)
        })
        .max()
}

pub(super) fn settle(
    state: &mut PlayerState,
    activity: Activity<'_>,
    battle: &Battle,
    report: &Value,
    outcome: &mut Finish,
) -> Result<Option<bool>, RuleError> {
    let stage_id = battle.stage_id.as_str();
    let stage = open_stage(activity, stage_id, battle.started_at)
        .ok_or_else(|| RuleError::internal("开战关卡已从创伤干预配置移除"))?;
    let total = missions(stage).count() as i64;
    let Some(progress) = reported_waves(report, total) else {
        return Ok(None);
    };
    outcome.progress = progress;
    for (mission, _, points) in
        missions(stage).filter(|(_, wave, _)| (1..=outcome.progress).contains(wave))
    {
        let path = [
            "activity",
            TYPE,
            activity.id,
            "spStages",
            stage_id,
            "missions",
            mission,
        ];
        if state
            .get(&path)
            .and_then(|mission| mission["state"].as_i64())
            .is_some_and(|status| status > 0)
        {
            continue;
        }
        state.set_value(&path, json!({"target":1,"value":1,"state":MISSION_DONE}))?;
        outcome.milestone_got += points;
    }
    Ok(Some(total > 0 && progress == total))
}
