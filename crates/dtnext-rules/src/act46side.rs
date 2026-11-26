//! 「雪山降临1101」重建玩法的玩家活动状态与结算。

mod content;
mod game;

use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards_with_chars;
use crate::RuleError;

use content::{Activity, Stage, ACTIVITY_TYPE as TYPE};
use game::{Game, RunState};

const MAIN_ENTRY: &str = "main_01-10";
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const PASSED: i64 = 2;

#[derive(Clone, Copy)]
pub enum Action<'a> {
    Start(&'a str),
    Move(i32),
    Mine(i32),
    EndRound,
    Settle,
}

pub enum Outcome {
    Started,
    Turn(TurnOutcome),
    Settled(Settlement),
}

pub struct TurnOutcome {
    pub task_progressed: bool,
    pub combo: bool,
    pub before_task_ids: Vec<String>,
}

pub struct Settlement {
    pub stage_id: String,
    pub resources: BTreeMap<String, i64>,
    pub score: i64,
    pub target: i64,
    pub is_high_score: bool,
    pub rewards: Vec<Value>,
    pub newly_unlocked: Option<String>,
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Option<String>, RuleError> {
    let Some(activity) = content::active(package, now)? else {
        return Ok(None);
    };
    if cleared_stage.is_some_and(|stage| stage != activity.entry_requirement && stage != MAIN_ENTRY)
    {
        return Ok(None);
    }
    refresh_activity(state, &activity, now).map(|opened| opened.then_some(activity.id))
}

fn refresh_activity(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
) -> Result<bool, RuleError> {
    let id = &activity.id;
    let base = ["activity", TYPE, id];
    let was_open = state.get(&["activity", TYPE, id, "outerOpen"]) == Some(Value::Bool(true));
    let entry_passed = [MAIN_ENTRY, &activity.entry_requirement]
        .iter()
        .all(|stage| {
            state
                .get_i64(&["dungeon", "stages", stage, "state"])
                .is_some_and(|value| value >= 2)
        });
    let open = was_open || entry_passed;
    match state.get(&base) {
        None | Some(Value::Null) => {
            state.set_value(
                &base,
                json!({"coin":0,"favorList":[],"outerOpen":open,"game":null,"monoStages":{}}),
            )?;
        }
        Some(Value::Object(saved)) => {
            for (field, value) in [
                ("coin", json!(0)),
                ("favorList", json!([])),
                ("game", Value::Null),
            ] {
                if !saved.contains_key(field) {
                    state.set_value(&["activity", TYPE, id, field], value)?;
                }
            }
            state.set_value(&["activity", TYPE, id, "outerOpen"], json!(open))?;
        }
        Some(_) => return Err(RuleError::internal("研发部活动存档结构无效")),
    }
    unlock_stages(state, activity, now, open)?;
    Ok(open && !was_open)
}

fn unlock_stages(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    open: bool,
) -> Result<Option<String>, RuleError> {
    let mut previous_passed = open;
    let mut newly_unlocked = None;
    for stage in &activity.stages {
        let path = ["activity", TYPE, &activity.id, "monoStages", &stage.id];
        let mut row = state
            .get(&path)
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({"state":LOCKED,"highScore":0}));
        let status = row.get("state").and_then(Value::as_i64).unwrap_or(LOCKED);
        if status == LOCKED && previous_passed && now >= stage.start_ts {
            row["state"] = json!(UNLOCKED);
            newly_unlocked = Some(stage.id.clone());
        }
        previous_passed = status == PASSED;
        state.set_value(&path, row)?;
    }
    Ok(newly_unlocked)
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    uid: &str,
    activity_id: &str,
    action: Action<'_>,
) -> Result<Outcome, RuleError> {
    let activity = content::load(package, activity_id)?;
    let deadline = if matches!(action, Action::Settle) {
        activity.reward_end_ts
    } else {
        activity.end_ts
    };
    if now < activity.start_ts || now > deadline {
        return Err(RuleError::bad_request("研发部当前未开放"));
    }
    refresh_activity(state, &activity, now)?;
    if state.get(&["activity", TYPE, activity_id, "outerOpen"]) != Some(Value::Bool(true)) {
        return Err(RuleError::bad_request("请先通关研发部的前置关卡"));
    }

    let game_path = ["activity", TYPE, activity_id, "game"];
    let private_path = ["act46side", activity_id];
    let saved = state.get(&game_path).filter(|value| !value.is_null());
    if let Action::Start(stage_id) = action {
        let stage = activity
            .stage(stage_id)
            .ok_or_else(|| RuleError::bad_request("未知的重建场地"))?;
        if stage.start_ts > now || stage_status(state, activity_id, &stage.id) < UNLOCKED {
            return Err(RuleError::bad_request("重建场地尚未解锁"));
        }
        if let Some(game) = saved {
            if game.get("stageId").and_then(Value::as_str) == Some(stage_id) {
                return Ok(Outcome::Started);
            }
            return Err(RuleError::bad_request("请先结算正在进行的重建"));
        }
        let (game, run) = Game::start(&activity, stage, uid, now)?;
        state.set_value(&game_path, encode(&game)?)?;
        ext_set(state, &private_path, encode(&run)?)?;
        return Ok(Outcome::Started);
    }

    let mut game: Game =
        decode(saved.ok_or_else(|| RuleError::bad_request("没有正在进行的重建"))?)?;
    let stage = activity
        .stage(&game.stage_id)
        .ok_or_else(|| RuleError::internal("进行中的场地缺少配置"))?;
    if matches!(action, Action::Settle) {
        let run = ext_get(state, &private_path).map(decode).transpose()?;
        let mut settlement = settle(state, package, &activity, stage, &game, run, now)?;
        state.set_value(&game_path, Value::Null)?;
        ext_remove(state, &private_path)?;
        settlement.newly_unlocked = unlock_stages(state, &activity, now, true)?;
        return Ok(Outcome::Settled(settlement));
    }

    let mut run = match ext_get(state, &private_path) {
        Some(value) => decode(value)?,
        None => RunState::resume(&activity, &game, uid),
    };
    let outcome = game.play(&activity, stage, &mut run, action)?;
    state.set_value(&game_path, encode(&game)?)?;
    ext_set(state, &private_path, encode(&run)?)?;
    Ok(Outcome::Turn(outcome))
}

fn stage_status(state: &mut PlayerState, activity_id: &str, stage_id: &str) -> i64 {
    state
        .get_i64(&[
            "activity",
            TYPE,
            activity_id,
            "monoStages",
            stage_id,
            "state",
        ])
        .unwrap_or(LOCKED)
}

fn settle(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    stage: &Stage,
    game: &Game,
    run: Option<RunState>,
    now: i64,
) -> Result<Settlement, RuleError> {
    let path = ["activity", TYPE, &activity.id, "monoStages", &stage.id];
    let old_high = state
        .get_i64(&[path[0], path[1], path[2], path[3], path[4], "highScore"])
        .unwrap_or(0);
    let score = game.score();
    let old_status = stage_status(state, &activity.id, &stage.id);
    let passed = score >= stage.task_required_amount;
    let rewards = if passed && old_status != PASSED {
        grant_rewards_with_chars(state, package, now, &stage.rewards)?.reward_items
    } else {
        Vec::new()
    };
    state.set_value(&path, json!({"state": if passed { PASSED } else { old_status }, "highScore": old_high.max(score)}))?;
    if passed {
        crate::medal_progress::record_rebuild_clear(state, package, now, &activity.id)?;
    }
    let resources = run
        .map(|run| run.resources)
        .unwrap_or_else(|| game.visible_resources());
    Ok(Settlement {
        stage_id: stage.id.clone(),
        resources,
        score,
        target: stage.task_required_amount,
        is_high_score: score > old_high,
        rewards,
        newly_unlocked: None,
    })
}

fn encode(value: &impl serde::Serialize) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(|error| RuleError::internal(error.to_string()))
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, RuleError> {
    serde_json::from_value(value)
        .map_err(|error| RuleError::internal(format!("重建存档结构无效: {error}")))
}
