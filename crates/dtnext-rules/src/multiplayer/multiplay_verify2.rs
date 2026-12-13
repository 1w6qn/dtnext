mod battle;
mod content;
mod lobby;
mod progression;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{RuleError, medal_progress::settle_ungrouped_activity_medals};

pub const ID: &str = "act2vmulti";
pub const FAMILY: &str = "MULTIPLAY_VERIFY2";
const EXT: &str = "multiplayVerify2";
const ROOT: [&str; 3] = ["activity", FAMILY, ID];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    GetInfo,
    SetSquads,
    CreateTeam,
    JoinTeam,
    StartMatch,
    QueryMatch,
    GuideBattleStart,
    GuideBattleFinish,
    BattleStart,
    BattleFinish,
    RecordOutcome,
    Report,
    ClaimMilestone,
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    id == ID && content::window(package).is_some()
}

pub(crate) fn stage_belongs(package: &Package, stage_id: &str) -> bool {
    stage_id
        .split_once('-')
        .is_some_and(|(id, _)| is_activity(package, id))
}

pub fn entered(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", crate::team_quest::MAIN_ENTRY, "state"])
        .is_some_and(|value| value >= 2)
}

pub fn reward_open(package: &Package, now: i64) -> bool {
    content::window(package).is_some_and(|window| (window.start..=window.reward_end).contains(&now))
}

fn need_playing(package: &Package, now: i64) -> Result<(), RuleError> {
    if !content::window(package).is_some_and(|window| (window.start..=window.end).contains(&now)) {
        return Err(RuleError::bad_request("罗德岛促融共竞比赛时段未开放"));
    }
    Ok(())
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    if args["activityId"] != ID || !reward_open(package, now) || !entered(state) {
        return Err(RuleError::bad_request("罗德岛促融共竞入口未开放"));
    }
    if matches!(
        action,
        Action::CreateTeam
            | Action::JoinTeam
            | Action::StartMatch
            | Action::QueryMatch
            | Action::SetSquads
            | Action::GuideBattleStart
            | Action::BattleStart
    ) {
        need_playing(package, now)?;
    }
    refresh(state, package, now)?;
    let data = content::load()?;
    match action {
        Action::GetInfo => Ok(json!({})),
        Action::QueryMatch => Ok(json!({"result": i64::from(lobby::banned(state, now))})),
        Action::SetSquads => lobby::set_squads(state, package, data, args),
        Action::CreateTeam | Action::JoinTeam | Action::StartMatch => {
            lobby::admission(state, package, data, uid, now, action, args)
        }
        Action::GuideBattleStart | Action::BattleStart => battle::start(
            state,
            package,
            data,
            uid,
            now,
            args,
            action == Action::GuideBattleStart,
        ),
        Action::GuideBattleFinish => battle::finish_training(state, package, data, now, args),
        Action::BattleFinish | Action::RecordOutcome => {
            battle::finish_multi(state, package, data, now, args, action)
        }
        Action::Report => lobby::report(state, data, now, args),
        Action::ClaimMilestone => {
            claim_milestones(state, package, data, now, args["milestoneId"].as_str())
        }
    }
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !reward_open(package, now) || !entered(state) {
        return Ok(());
    }
    let data = content::load()?;
    let defaults = [
        ("squads", json!({"prefer": [], "backup": []})),
        ("dailyMission", json!({"process": 0, "state": 0})),
        ("milestone", json!({"point": 0, "got": []})),
        ("stage", json!({})),
        (
            "match",
            json!({"beMentorCnt": 0, "lockMentor": false, "bannedUntilTs": 0}),
        ),
        ("globalBan", json!(false)),
    ];
    for (key, value) in defaults {
        let path = [ROOT[0], ROOT[1], ROOT[2], key];
        if state.get(&path).is_none_or(|current| current.is_null()) {
            state.set_value(&path, value)?;
        }
    }
    progression::refresh_daily(state, now)?;
    for (id, map) in &data.map_datas {
        let path = [ROOT[0], ROOT[1], ROOT[2], "stage", id.as_str()];
        let unlocked = data.mode_unlocked(state, &map.mode_id);
        if state.get(&path).is_none_or(|entry| entry.is_null()) {
            state.set_value(&path, json!({"stageId": id, "score": 0, "state": i64::from(unlocked), "startTimes": 0, "completeTimes": 0}))?;
        } else if unlocked
            && state.get_i64(&[path[0], path[1], path[2], path[3], path[4], "state"]) != Some(1)
        {
            state.set_i64(&[path[0], path[1], path[2], path[3], path[4], "state"], 1)?;
        }
    }
    crate::mission::refresh_multiplay_verify2_missions(state, package, now)?;
    Ok(())
}

pub(crate) fn stage_score(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&[ROOT[0], ROOT[1], ROOT[2], "stage", id, "score"])
        .unwrap_or(0)
        .max(0)
}

pub(crate) use progression::grant_points;

fn claim_milestones(
    state: &mut PlayerState,
    package: &Package,
    data: &content::Content,
    now: i64,
    milestone_id: Option<&str>,
) -> Result<Value, RuleError> {
    let result = progression::claim(state, package, data, now, milestone_id)?;
    let medals = settle_ungrouped_activity_medals(state, package, now, ID)?;
    let mut response = json!({"items": result.items});
    if milestone_id.is_none() {
        response["milestoneList"] = json!(result.milestones);
    }
    if !medals.is_empty() {
        response["pushMessage"] = json!([{"path":"medalFinish","payload":{"idList":medals}}]);
    }
    Ok(response)
}
