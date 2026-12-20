mod content;
mod missions;
mod squad;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};
use crate::RuleError;
use content::{catalog, Stage, FAMILY};

pub use content::{BattleCounters, Floor, ID};
pub(crate) use missions::{claim_progress, mission_reward_activity};
pub use squad::{Squad, SquadItem};

const UNLOCKED: i64 = 0;
const PLAYED: i64 = 1;
const COMPLETE: i64 = 3;
const EXT: &str = "multiplay";
const RECENT: &[&str] = &[EXT, "lastScene"];
const ACTIVE: &[&str] = &[EXT, "activeScene"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CopySquad,
    CreateTeam,
    GetFriendTeamList,
    JoinTeam,
    SquadFormation,
    SetSquadName,
    BattleStart,
    BattleFinish,
    StartMatch,
    QueryMatch,
    GetForbiddenStatus,
    UploadClientLog,
    RecordOutcome,
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    require_activity(args)?;
    let opened = catalog().battle_open(now) && catalog().entry_unlocked(state);
    match action {
        Action::BattleFinish => {
            if ext_get(state, ACTIVE).is_some() {
                return Ok(json!({"result":1, "partnerUid":null}));
            }
            return Ok(match ext_get(state, RECENT) {
                Some(recent) => json!({"result":0, "partnerUid":recent["partnerUid"]}),
                None => json!({"result":1, "partnerUid":null}),
            });
        }
        Action::RecordOutcome => return record_scene(state, package, now, args),
        Action::BattleStart => {
            let started_at = args["startedAt"].as_i64().unwrap_or(0);
            let scene = field(args, "sceneId")?;
            let (Some(stage), Some(partner)) =
                (args["stageId"].as_str(), args["partnerUid"].as_str())
            else {
                return Ok(json!({"result":1}));
            };
            if !catalog().battle_open(started_at)
                || now < started_at
                || !catalog().entry_unlocked(state)
                || catalog()
                    .stage(stage)
                    .is_none_or(|stage| !stage_unlocked(state, stage))
                || partner == uid
            {
                return Ok(json!({"result":1}));
            }
            if ext_get(state, RECENT).is_none_or(|stored| stored["sceneId"] != scene) {
                ext_set(
                    state,
                    ACTIVE,
                    json!({"sceneId":scene, "startedAt":started_at}),
                )?;
            }
            return Ok(json!({"result":0}));
        }
        _ => {}
    }

    if !opened {
        return Err(RuleError::bad_request("罗德岛防御协议未开放或未解锁"));
    }
    match action {
        Action::CreateTeam | Action::JoinTeam | Action::StartMatch => {
            if action == Action::StartMatch && matching_frozen_until(state, now) > 0 {
                return Ok(json!({"result":1}));
            }
            Ok(squad::admission(state, uid))
        }
        Action::QueryMatch | Action::GetFriendTeamList => Ok(json!({"result":0})),
        Action::CopySquad | Action::SquadFormation | Action::SetSquadName => {
            squad::edit(state, action, args)
        }
        _ => unreachable!("handled before entry check"),
    }
}

/// 客户端的 frozen 是绝对时间戳，已过期时回零。
pub fn forbidden_status(
    state: &mut PlayerState, now: i64, has_content: bool, args: &Value,
) -> Result<Value, RuleError> {
    require_activity(args)?;
    let opened = has_content && catalog().battle_open(now) && catalog().entry_unlocked(state);
    let frozen = matching_frozen_until(state, now);
    Ok(json!({"frozen": frozen, "multiplayerClose": !opened}))
}

fn require_activity(args: &Value) -> Result<(), RuleError> {
    if args["activityId"] != ID {
        return Err(RuleError::bad_request("未知多维合作活动"));
    }
    Ok(())
}

fn matching_frozen_until(state: &mut PlayerState, now: i64) -> i64 {
    ext_get_i64(state, &[EXT, "frozen"]).filter(|until| *until > now).unwrap_or(0)
}

/// 客户端可能在活动结束或进程重启后补传；只认本账号持久化的当前/最近一场。
pub fn validate_client_log(state: &mut PlayerState, now: i64, args: &Value) -> Result<Value, RuleError> {
    require_activity(args)?;
    let scene = field(args, "sceneId")?;
    let known = [ACTIVE, RECENT].into_iter().any(|key| {
        ext_get(state, key).is_some_and(|stored| {
            stored["sceneId"] == scene && stored["startedAt"].as_i64().is_some_and(|start| {
                catalog().battle_open(start) && (0..=86_400).contains(&now.saturating_sub(start))
            })
        })
    });
    if !known {
        return Err(RuleError::bad_request("未知或已过期的多维合作战斗"));
    }
    Ok(json!({}))
}

fn field<'a>(args: &'a Value, name: &str) -> Result<&'a str, RuleError> {
    args[name]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少多维合作字段 {name}")))
}

fn record_scene(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let scene = field(args, "sceneId")?;
    let stage_id = field(args, "stageId")?;
    let partner = field(args, "partnerUid")?;
    let started_at = args["startedAt"]
        .as_i64()
        .filter(|start| *start <= now && catalog().battle_open(*start))
        .ok_or_else(|| RuleError::bad_request("无效的多维合作开战时间"))?;
    let recent = ext_get(state, RECENT);
    if recent
        .as_ref()
        .is_some_and(|stored| stored["sceneId"] == scene)
    {
        return Ok(json!({"result":0}));
    }
    let active = ext_get(state, ACTIVE);
    // A late delivery can never replace a newer in-progress scene or receipt.
    if active
        .as_ref()
        .is_some_and(|stored| stored["sceneId"] != scene)
        || recent
            .as_ref()
            .and_then(|stored| stored["startedAt"].as_i64())
            .is_some_and(|start| start > started_at)
    {
        return Err(RuleError::bad_request("多维合作战斗结算已过期"));
    }
    if args["eligible"].as_bool() == Some(true) {
        let floor = Deserialize::deserialize(&args["floor"])
            .map_err(|_| RuleError::bad_request("无效的多维合作楼层"))?;
        let counters = Deserialize::deserialize(&args["counters"])
            .map_err(|_| RuleError::bad_request("无效的多维合作战报"))?;
        record_battle(
            state,
            package,
            started_at,
            BattleOutcome {
                stage_id,
                floor,
                won: args["won"].as_bool() == Some(true),
                counters: &counters,
            },
        )?;
    }
    if args["abandoned"].as_bool() == Some(true) && args["matched"].as_bool() == Some(true) {
        let strikes = ext_get_i64(state, &[EXT, "recentLeaves", "count"]).unwrap_or(0);
        let opened = ext_get_i64(state, &[EXT, "recentLeaves", "openedAt"]).unwrap_or(0);
        let (count, opened) = if (0..3600).contains(&now.saturating_sub(opened)) {
            (strikes.saturating_add(1), opened)
        } else {
            (1, now)
        };
        ext_set(
            state,
            &[EXT, "recentLeaves"],
            json!({"count":count,"openedAt":opened}),
        )?;
        if count >= 3 {
            ext_set_i64(state, &[EXT, "frozen"], now.saturating_add(300))?;
        }
    }
    crate::ext::ext_remove(state, ACTIVE)?;
    ext_set(
        state,
        RECENT,
        json!({"sceneId":scene, "partnerUid":partner, "startedAt":started_at}),
    )?;
    Ok(json!({"result":0}))
}

pub fn reward_window_open(now: i64) -> bool {
    catalog().rewards_open(now)
}

pub fn battle_window_open(now: i64) -> bool {
    catalog().battle_open(now)
}
pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let catalog = catalog();
    if !catalog.rewards_open(now) || !catalog.entry_unlocked(state) {
        return Ok(());
    }

    let troop = ["activity", FAMILY, ID, "troop"];
    if state.get(&troop).is_none_or(|value| value.is_null()) {
        state.set_value(&troop, json!({}))?;
    }
    refresh_stages(state)?;
    missions::refresh(state, package, now)
}

fn stage_unlocked(state: &mut PlayerState, stage: &Stage) -> bool {
    stage.unlock_stages.iter().all(|required| {
        state
            .get_i64(&["activity", FAMILY, ID, "stages", required, "state"])
            .is_some_and(|value| value >= COMPLETE)
    })
}

fn refresh_stages(state: &mut PlayerState) -> Result<(), RuleError> {
    for stage in &catalog().stages {
        let path = ["activity", FAMILY, ID, "stages", stage.id.as_str()];
        if state.get(&path).is_none_or(|value| value.is_null()) && stage_unlocked(state, stage) {
            state.set_value(
                &path,
                json!({"stageId": stage.id, "state": UNLOCKED, "completeTimes": 0}),
            )?;
        }
    }
    Ok(())
}

struct BattleOutcome<'a> {
    stage_id: &'a str,
    floor: Floor,
    won: bool,
    counters: &'a BattleCounters,
}

fn record_battle(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    outcome: BattleOutcome<'_>,
) -> Result<(), RuleError> {
    let catalog = catalog();
    let stage = catalog
        .stage(outcome.stage_id)
        .filter(|stage| stage_unlocked(state, stage))
        .filter(|_| catalog.battle_open(started_at) && catalog.entry_unlocked(state))
        .ok_or_else(|| RuleError::bad_request("罗德岛防御协议关卡未解锁或已关闭"))?;
    let progress = |field| ["activity", FAMILY, ID, "stages", stage.id.as_str(), field];
    let rank = state.get_i64(&progress("state")).unwrap_or(UNLOCKED);
    let complete_times = state.get_i64(&progress("completeTimes")).unwrap_or(0);
    state.set_value(&progress("stageId"), json!(stage.id))?;
    let new_rank = if outcome.won { COMPLETE } else { PLAYED };
    state.set_i64(&progress("state"), rank.max(new_rank))?;
    if outcome.won {
        let count = complete_times
            .max(i64::from(rank >= COMPLETE))
            .saturating_add(1)
            .min(i64::from(i32::MAX));
        state.set_i64(&progress("completeTimes"), count)?;
    } else if !state.contains(&progress("completeTimes")) {
        state.set_i64(&progress("completeTimes"), 0)?;
    }
    refresh_stages(state)?;
    missions::record_battle(
        state,
        package,
        started_at,
        stage,
        outcome.floor,
        outcome.won,
        outcome.counters,
    )
}
