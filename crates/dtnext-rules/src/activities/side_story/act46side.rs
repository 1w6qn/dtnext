pub(crate) mod battle;
mod content;
pub(crate) mod currency;
mod game;
mod rewards;

pub use battle::{stage_belongs, TRAP_DOMAIN};

use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use crate::activities::missions::StageMissionActivity;
use crate::PlayerEdit;
use crate::activities::shared::sidestory::ActivityEntry;
use crate::ext::{ext_get, ext_remove, ext_write};
use content::{Activity, Stage, ACTIVITY_TYPE as TYPE};
use game::{Game, RunState};

pub const MAIN_ENTRY: &str = "main_01-10";
pub use dtnext_rules_core::activity::act46side::edition_at;
pub(crate) use dtnext_rules_core::activity::act46side::{ORIGINAL, RERUN};

pub(crate) const FAVOR_CHARACTERS: [&str; 4] = [
    "char_1045_svash2",
    "char_1046_sbell2",
    "char_1047_halo2",
    "char_4211_snhunt",
];
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const PASSED: i64 = 2;

pub struct StartGame {
    pub activity_id: String,
    pub stage_id: String,
}

pub struct MoveTo {
    pub activity_id: String,
    pub index: i32,
}

pub struct Mining {
    pub activity_id: String,
    pub index: i32,
}

pub struct EndRound {
    pub activity_id: String,
}

pub struct SettleGame {
    pub activity_id: String,
}

enum Action {
    Move(i32),
    Mine(i32),
    EndRound,
}

pub struct TurnOutcome {
    pub task_progressed: bool,
    pub combo: bool,
    pub before_task_id_list: Vec<String>,
}

pub struct Settlement {
    pub stage_id: String,
    pub resource: BTreeMap<String, i64>,
    pub score: i64,
    pub target: i64,
    pub is_high_score: bool,
    pub rewards: Vec<Value>,
    pub push_message: Option<[Value; 1]>,
}

pub fn may_refresh(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some() || battle::archive(package, now).is_some()
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> RuleResult<Option<String>> {
    if cleared_stage.is_none_or(|stage| stage == MAIN_ENTRY) {
        battle::carry_archive_unlock(state, package, now)?;
        battle::seed_stage_entries(state, package, now)?;
        battle::refresh_traps(state, package, now)?;
    }
    let id = some_or!(edition_at(package, now, true), return Ok(None));
    let activity = content::load(package, id)?;
    if cleared_stage.is_some_and(|stage| stage != activity.entry_requirement && stage != MAIN_ENTRY)
    {
        return Ok(None);
    }
    let entry = refresh_activity(state, &activity, now, cleared_stage.is_none())?;
    currency::sync(state, id)?;
    StageMissionActivity::Rebuild.refresh(state, package, now)?;
    Ok((cleared_stage.is_some() && entry.newly_opened()).then_some(activity.id))
}

fn refresh_activity(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    defer_entry: bool,
) -> RuleResult<ActivityEntry> {
    let id = &activity.id;
    let base = ["activity", TYPE, id];
    let saved = state.object_row(&base).filter(|row| !row.is_null());
    RuleError::internal_if(saved.is_some_and(|row| !row.is_object()), "研发部活动存档结构无效")?;
    let missing = saved.is_none();
    let previous = saved.and_then(|row| row.get_bool("outerOpen"));
    let entry = ActivityEntry::resolve(previous, || {
        stage_cleared(state, MAIN_ENTRY) && stage_cleared(state, &activity.entry_requirement)
    });
    if missing {
        state.set_value(
            &base,
            json!({"coin":0,"favorList":FAVOR_CHARACTERS,"outerOpen":entry.open,"game":null,"monoStages":{}}),
        )?;
    } else {
        state.set_if_missing(&["activity", TYPE, id, "coin"], || json!(0))?;
        state.set_if_missing(&["activity", TYPE, id, "game"], || Value::Null)?;
        state.set_value(&["activity", TYPE, id, "favorList"], json!(FAVOR_CHARACTERS))?;
        state.set_value(&["activity", TYPE, id, "outerOpen"], json!(entry.open))?;
    }
    let stage = unlock_stages(state, activity, now, entry.open)?;
    if previous == Some(true) {
        if let Some(stage) = stage {
            crate::system_push::enqueue(state, "act46sideMonoStageUnlock",
                json!({"actId":id,"stageId":stage}))?;
        }
    } else if defer_entry {
        entry.notify(state, id, "act46sideOuterOpen")?;
    }
    Ok(entry)
}

fn unlock_stages(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    open: bool,
) -> RuleResult<Option<String>> {
    let mut previous_passed = open;
    let mut newly_unlocked = None;
    for stage in &activity.stages {
        let path = ["activity", TYPE, &activity.id, "monoStages", &stage.id];
        let saved = state.object_row(&path).filter(|row| row.is_object());
        let status = saved.and_then(|row| row.get_i64("state")).unwrap_or(LOCKED);
        let unlock = status == LOCKED && previous_passed && now >= stage.start_ts;
        if unlock {
            newly_unlocked = Some(stage.id.clone());
        }
        previous_passed &= status == PASSED;
        if saved.is_none() {
            let next = if unlock { UNLOCKED } else { LOCKED };
            state.set_value(&path, json!({"state":next,"highScore":0}))?;
        } else if unlock {
            state.set_value_with_delta_root(&path, &["state"], json!(UNLOCKED))?;
        }
    }
    Ok(newly_unlocked)
}

fn ready(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    settling: bool,
) -> RuleResult<Activity> {
    let activity = content::load(package, activity_id)?;
    let deadline = if settling { activity.reward_end_ts } else { activity.end_ts };
    RuleError::reject_if(now < activity.start_ts || now > deadline, "研发部当前未开放")?;
    if !refresh_activity(state, &activity, now, true)?.open {
        return Err(RuleError::bad_request("请先通关研发部的前置关卡"));
    }
    Ok(activity)
}

pub fn start_game(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: StartGame,
    uid: &str,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let stage_id = command.stage_id.as_str();
    let activity = ready(state, package, now, id, false)?;
    let stage = activity.stage(stage_id).or_bad_request("未知的重建场地")?;
    RuleError::reject_if(stage.start_ts > now || !stage_available(state, &activity, stage), "重建场地尚未解锁")?;
    let game_path = ["activity", TYPE, id, "game"];
    if let Some(game) = state.object_row(&game_path).filter(|row| !row.is_null()) {
        if game.get_str("stageId").as_deref() == Some(stage_id) {
            return Ok(());
        }
        return Err(RuleError::bad_request("请先结算正在进行的重建"));
    }
    let (game, run) = Game::start(&activity, stage, uid, now)?;
    state.set_value(&game_path, serde_json::to_value(&game)?)?;
    ext_write(state, &["act46side", id], &run)?;
    Ok(())
}

fn current_game<'a>(state: &mut PlayerState, activity: &'a Activity) -> RuleResult<(Game, &'a Stage)> {
    let saved = state.get(&["activity", TYPE, &activity.id, "game"])
        .filter(|value| !value.is_null()).or_bad_request("没有正在进行的重建")?;
    let game: Game = decode(saved)?;
    let stage = activity.stage(&game.stage_id).or_internal("进行中的场地缺少配置")?;
    Ok((game, stage))
}

pub fn settle_game(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SettleGame,
) -> RuleResult<Settlement> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let activity = ready(state, package, now, id, true)?;
    let (game, stage) = current_game(state, &activity)?;
    let private_path = ["act46side", id];
    let run = ext_get(state, &private_path).map(decode).transpose()?;
    let mut settlement = settle(state, package, &activity, stage, &game, run, now)?;
    state.set_value(&["activity", TYPE, id, "game"], Value::Null)?;
    ext_remove(state, &private_path)?;
    settlement.push_message = unlock_stages(state, &activity, now, true)?.map(|stage_id| [json!({
        "path": "act46sideMonoStageUnlock",
        "payload": {"actId": id, "stageId": stage_id},
    })]);
    Ok(settlement)
}

pub fn move_to(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: MoveTo,
    uid: &str,
) -> RuleResult<TurnOutcome> {
    play(player.state, package, now, uid, &command.activity_id, Action::Move(command.index))
}

pub fn mining(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Mining,
    uid: &str,
) -> RuleResult<TurnOutcome> {
    play(player.state, package, now, uid, &command.activity_id, Action::Mine(command.index))
}

pub fn end_round(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: EndRound,
    uid: &str,
) -> RuleResult<TurnOutcome> {
    play(player.state, package, now, uid, &command.activity_id, Action::EndRound)
}

fn play(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    uid: &str,
    id: &str,
    action: Action,
) -> RuleResult<TurnOutcome> {
    let activity = ready(state, package, now, id, false)?;
    let (mut game, stage) = current_game(state, &activity)?;
    let private_path = ["act46side", id];
    let mut run = match ext_get(state, &private_path) {
        Some(value) => decode(value)?,
        None => RunState::resume(&activity, &game, uid),
    };
    let outcome = game.play(&activity, stage, &mut run, action)?;
    state.set_value(&["activity", TYPE, id, "game"], serde_json::to_value(&game)?)?;
    ext_write(state, &private_path, &run)?;
    Ok(outcome)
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
) -> RuleResult<Settlement> {
    let path = ["activity", TYPE, &activity.id, "monoStages", &stage.id];
    let old_high = state.get_i64_or_zero(&[path[0], path[1], path[2], path[3], path[4], "highScore"]);
    let score = game.score();
    let old_status = stage_status(state, &activity.id, &stage.id);
    let passed = score >= stage.task_required_amount;
    let rewards = if passed && old_status != PASSED {
        rewards::grant(state, package, now, stage)?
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
        resource: resources,
        score,
        target: stage.task_required_amount,
        is_high_score: score > old_high,
        rewards,
        push_message: None,
    })
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> RuleResult<T> {
    serde_json::from_value(value)
        .map_err(|error| RuleError::internal(format!("重建存档结构无效: {error}")))
}
