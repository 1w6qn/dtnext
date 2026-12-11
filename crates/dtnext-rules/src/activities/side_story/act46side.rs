//! 「雪山降临1101」期次、重建进度与结算。

pub(crate) mod battle;
mod content;
mod game;

pub use battle::{stage_belongs, TRAP_DOMAIN};

use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards_with_chars;
use crate::RuleError;

use content::{Activity, Stage, ACTIVITY_TYPE as TYPE};
use game::{Game, RunState};

pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const ORIGINAL: &str = "act46side";
pub(crate) const RERUN: &str = "act46sre";
pub(crate) const FAVOR_CHARACTERS: [&str; 4] = [
    "char_1045_svash2",
    "char_1046_sbell2",
    "char_1047_halo2",
    "char_4211_snhunt",
];
pub(crate) const MEDAL_TEMPLATE: &str = "Act46sidePassMonopolyStage";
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

pub fn edition_at(package: &Package, now: i64, include_reward: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        content::times(package, id).is_some_and(|(start, end, reward_end)| {
            (start..=if include_reward { reward_end } else { end }).contains(&now)
        })
    })
}

pub fn may_refresh(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some() || battle::archive(package, now).is_some()
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Option<String>, RuleError> {
    if cleared_stage.is_none_or(|stage| stage == MAIN_ENTRY) {
        battle::carry_archive_unlock(state, package, now)?;
        battle::seed_stage_entries(state, package, now)?;
        battle::refresh_traps(state, package, now)?;
    }
    let Some(id) = edition_at(package, now, true) else {
        return Ok(None);
    };
    let activity = content::load(package, id)?;
    if cleared_stage.is_some_and(|stage| stage != activity.entry_requirement && stage != MAIN_ENTRY)
    {
        return Ok(None);
    }
    let opened = refresh_activity(state, &activity, now)?;
    crate::grant::sync_act46_currency(state, id)?;
    crate::mission::refresh_act46side_missions(state, package, now)?;
    Ok(opened.then_some(activity.id))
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
                json!({"coin":0,"favorList":FAVOR_CHARACTERS,"outerOpen":open,"game":null,"monoStages":{}}),
            )?;
        }
        Some(Value::Object(saved)) => {
            for (field, value) in [("coin", json!(0)), ("game", Value::Null)] {
                if !saved.contains_key(field) {
                    state.set_value(&["activity", TYPE, id, field], value)?;
                }
            }
            state.set_value(
                &["activity", TYPE, id, "favorList"],
                json!(FAVOR_CHARACTERS),
            )?;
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
        previous_passed &= status == PASSED;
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
        if stage.start_ts > now || !stage_available(state, &activity, stage) {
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

fn stage_available(state: &mut PlayerState, activity: &Activity, stage: &Stage) -> bool {
    activity
        .stages
        .iter()
        .take_while(|earlier| earlier.id != stage.id)
        .all(|earlier| stage_status(state, &activity.id, &earlier.id) == PASSED)
        && stage_status(state, &activity.id, &stage.id) >= UNLOCKED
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
        grant_rebuild_rewards(state, package, now, &stage.rewards)?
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

fn grant_rebuild_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[crate::grant::RewardBundle],
) -> Result<Vec<Value>, RuleError> {
    use crate::economy::consumable::{self, GrantSource};

    let mut items = Vec::new();
    for reward in rewards {
        if reward.id == "randomMaterial_act46side" {
            // 两期共有同一道具，复用该物品已核实的永久实例期限，不套用活动结束时间。
            let expiry = crate::shop_items::consumable_expiry(package, reward)
                .map_err(|_| RuleError::internal("重建应急救援包缺少有效的永久期限定义"))?;
            consumable::grant(state, &reward.id, reward.count, expiry, GrantSource::Activity)?;
            items.push(json!({
                "type": reward.item_type, "id": reward.id, "count": reward.count, "charGet": null,
            }));
        } else {
            let granted =
                grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?;
            items.extend(granted.reward_items);
        }
    }
    Ok(items)
}

fn encode(value: &impl serde::Serialize) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(|error| RuleError::internal(error.to_string()))
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, RuleError> {
    serde_json::from_value(value)
        .map_err(|error| RuleError::internal(format!("重建存档结构无效: {error}")))
}
