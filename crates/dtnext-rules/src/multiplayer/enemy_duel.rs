//! 争锋频道活动存档、对局凭证和结算入口。

mod content;
pub mod live;
mod settle;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
use crate::grant::grant_rewards_with_chars;
use crate::RuleError;

use content::{default_stage, Activity, TYPE};
use settle::ResultData;

pub use content::{Mode, ModeKind};

const EXT: &str = "enemyDuel";
const MAIN_ENTRY: &str = "main_01-10";
const RETAINED_SCENES: usize = 32;

#[derive(Deserialize, Serialize)]
struct Battle {
    id: String,
    mode_id: String,
    stage_id: String,
    login_time: i64,
    started_at: i64,
}

#[derive(Deserialize, Serialize)]
struct SingleReceipt {
    battle: Battle,
    response: Value,
}

#[derive(Default, Deserialize, Serialize)]
struct Scene {
    mode_id: String,
    updated_at: i64,
    battle: Option<Battle>,
    result: Option<ResultData>,
    response: Option<Value>,
}

pub fn is_activity(package: &Package, activity_id: &str) -> bool {
    content::basic(package, activity_id).is_some()
}

pub(crate) fn rank_progress(state: &mut PlayerState, activity_id: &str, limit: i64) -> Option<i64> {
    settle::rank_progress(state, activity_id, limit)
}

pub fn refresh(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<(), RuleError> {
    let Some(package) = package.filter(|_| entry_unlocked(state)) else {
        return Ok(());
    };
    let mut ids: Vec<_> = content::details(package).map(|(id, _)| id).collect();
    ids.sort_unstable();
    for id in ids {
        if let Some(activity) = content::load(package, id) {
            if (activity.start..=activity.reward_end).contains(&now) {
                initialize(state, activity)?;
                daily_refresh(state, activity.id, now)?;
            }
        }
    }
    Ok(())
}

pub fn mode(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    activity_id: &str,
    mode_id: &str,
) -> Result<Mode, RuleError> {
    let activity = activity(package, activity_id)?;
    available_mode(state, activity, now, mode_id)
}

/// 在分片候选态执行。`recordMulti` 的结果来自会话服，`battleId` 由分片生成并随命令入 WAL。
pub fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let activity = activity(package, text(args, "activityId")?)?;
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载"))?;
    let reward_window = !matches!(action, "singleBattleStart" | "multiBattleStart");
    let end = if reward_window {
        activity.reward_end
    } else {
        activity.end
    };
    if !entry_unlocked(state) || !(activity.start..=end).contains(&now) {
        return Err(RuleError::bad_request("争锋频道当前未开放"));
    }
    initialize(state, activity)?;
    daily_refresh(state, activity.id, now)?;
    match action {
        "singleBattleStart" => single_start(state, activity, now, args),
        "singleBattleFinish" => single_finish(state, package, activity, now, args),
        "multiBattleStart" => multi_start(state, activity, now, args),
        "recordMulti" => record_multi(state, activity, now, args),
        "multiBattleFinish" => multi_finish(state, package, activity, now, args),
        "claimMilestone" => claim(
            state,
            package,
            activity,
            now,
            Some(text(args, "milestoneId")?),
        ),
        "claimAllMilestones" => claim(state, package, activity, now, None),
        _ => Err(RuleError::bad_request("未知的争锋频道操作")),
    }
}

fn activity<'a>(package: Option<&'a Package>, id: &str) -> Result<Activity<'a>, RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载"))?;
    content::load(package, id).ok_or_else(|| RuleError::bad_request("未知的争锋频道活动"))
}

fn entry_unlocked(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

fn wire_bool(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| value.as_i64() == Some(1))
}

fn available_mode(
    state: &mut PlayerState,
    activity: Activity<'_>,
    now: i64,
    id: &str,
) -> Result<Mode, RuleError> {
    let row = activity
        .mode(id)
        .ok_or_else(|| RuleError::bad_request("未知的争锋频道模式"))?;
    let start = row
        .i64("StartTs")
        .unwrap_or(activity.start)
        .max(activity.start);
    let end = row.i64("EndTs").unwrap_or(activity.end).min(activity.end);
    if !entry_unlocked(state) || !(start..=end).contains(&now) {
        return Err(RuleError::bad_request("争锋频道模式未开放"));
    }
    if row.bool("IsMultiPlayer").unwrap_or(false)
        && state
            .get(&["activity", TYPE, activity.id, "globalBan"])
            .as_ref()
            .is_some_and(wire_bool)
    {
        return Err(RuleError::bad_request("争锋频道多人模式已禁用"));
    }
    if row.str("PreposedMode").is_some_and(|mode| !mode.is_empty()) {
        let unlocked = state
            .get(&["activity", TYPE, activity.id, "modeInfo", id, "isUnlock"])
            .as_ref()
            .is_some_and(wire_bool);
        if !unlocked {
            return Err(RuleError::bad_request("争锋频道多人模式未解锁"));
        }
    }
    configured_mode(state, activity, id)
}

fn configured_mode(
    state: &mut PlayerState,
    activity: Activity<'_>,
    id: &str,
) -> Result<Mode, RuleError> {
    let stage = state.get(&["activity", TYPE, activity.id, "modeInfo", id, "curStage"]);
    activity
        .mode_data(id, stage.as_ref().and_then(Value::as_str))
        .ok_or_else(|| RuleError::bad_request("争锋频道模式配置不完整"))
}

fn initialize(state: &mut PlayerState, activity: Activity<'_>) -> Result<(), RuleError> {
    let id = activity.id;
    if state
        .get(&["activity", TYPE, id])
        .is_none_or(|value| value.is_null())
    {
        state.set_value(
            &["activity", TYPE, id],
            json!({
                "milestone":{"point":0,"got":[]}, "dailyMission":{"process":0,"state":0},
                "modeInfo":{}, "globalBan":false
            }),
        )?;
    }
    for (mode_id, row) in activity.modes() {
        let path = ["activity", TYPE, id, "modeInfo", mode_id];
        if state.get(&path).is_some_and(|value| !value.is_null()) {
            continue;
        }
        let stage =
            default_stage(row).ok_or_else(|| RuleError::internal("争锋频道模式缺少关卡"))?;
        let unlock = row.str("PreposedMode").is_none_or(str::is_empty);
        state.set_value(
            &path,
            json!({"highScore":0,"curStage":stage,"isUnlock":unlock}),
        )?;
    }
    Ok(())
}

fn daily_refresh(state: &mut PlayerState, id: &str, now: i64) -> Result<(), RuleError> {
    let day = crate::reset::latest_game_day_start(now);
    let path = [EXT, id, "day"];
    let previous = ext_get_i64(state, &path);
    if previous.is_some_and(|previous| previous >= day) {
        return Ok(());
    }
    if previous.is_some() {
        state.set_value(
            &["activity", TYPE, id, "dailyMission"],
            json!({"process":0,"state":0}),
        )?;
    }
    ext_set_i64(state, &path, day)?;
    Ok(())
}

fn single_start(
    state: &mut PlayerState,
    activity: Activity<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let mode = available_mode(state, activity, now, text(args, "modeId")?)?;
    if mode.is_multi_player {
        return Err(RuleError::bad_request("此模式需要多人会话"));
    }
    let battle = new_battle(state, now, &mode, &mode.stage_id, args)?;
    ext_set(
        state,
        &[EXT, activity.id, "singlePending"],
        encode(&battle)?,
    )?;
    Ok(start_response(&battle.id))
}

fn single_finish(
    state: &mut PlayerState,
    package: &Package,
    activity: Activity<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let data = text(args, "data")?;
    let pending = read::<Battle>(state, &[EXT, activity.id, "singlePending"])?;
    let matched = pending.filter(|battle| report_matches(battle, data));
    let Some(battle) = matched else {
        let receipt = read::<SingleReceipt>(state, &[EXT, activity.id, "singleReceipt"])?;
        return receipt
            .filter(|receipt| report_matches(&receipt.battle, data))
            .map(|receipt| receipt.response)
            .ok_or_else(|| RuleError::bad_request("争锋频道战报与待结算对局不匹配"));
    };
    if now < battle.started_at
        || now.saturating_sub(battle.started_at)
            > activity.constants.f32("StageTimeMax").unwrap_or(3600.0) as i64
        || args
            .pointer("/battleData/isCheat")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty() && value != "0")
    {
        return Err(RuleError::bad_request("争锋频道战报校验失败或对局超时"));
    }
    let mode = configured_mode(state, activity, &battle.mode_id)?;
    let uid = player_id(state)?;
    let progress = settle::single_result(&mode, &uid, args)?;
    let response = settle::apply(state, package, now, activity, &mode, &progress, &uid)?;
    let receipt = SingleReceipt {
        battle,
        response: response.clone(),
    };
    ext_set(
        state,
        &[EXT, activity.id, "singleReceipt"],
        encode(&receipt)?,
    )?;
    ext_remove(state, &[EXT, activity.id, "singlePending"])?;
    Ok(response)
}

fn multi_start(
    state: &mut PlayerState,
    activity: Activity<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let scene_id = text(args, "sceneId")?;
    let mode = available_mode(state, activity, now, text(args, "modeId")?)?;
    let stage = text(args, "stageId")?;
    if !mode.is_multi_player || !mode.stage_ids.iter().any(|id| id == stage) {
        return Err(RuleError::bad_request("争锋频道会话关卡与模式不匹配"));
    }
    let mut scene = load_scene(state, activity.id, scene_id, &mode.mode_id)?;
    if let Some(battle) = scene.battle.as_ref() {
        return Ok(start_response(&battle.id));
    }
    let battle = new_battle(state, now, &mode, stage, args)?;
    let response = start_response(&battle.id);
    scene.battle = Some(battle);
    save_scene(state, activity.id, scene_id, now, scene)?;
    Ok(response)
}

fn record_multi(
    state: &mut PlayerState,
    activity: Activity<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let scene_id = text(args, "sceneId")?;
    let mode = configured_mode(state, activity, text(args, "modeId")?)?;
    if !mode.is_multi_player {
        return Err(RuleError::bad_request("该模式不接受多人结算"));
    }
    let mut scene = load_scene(state, activity.id, scene_id, &mode.mode_id)?;
    if scene.result.is_some() || scene.response.is_some() {
        return Ok(json!({}));
    }
    let progress = settle::multi_result(&mode, &player_id(state)?, args)?;
    scene.result = Some(progress);
    save_scene(state, activity.id, scene_id, now, scene)?;
    Ok(json!({}))
}

fn multi_finish(
    state: &mut PlayerState,
    package: &Package,
    activity: Activity<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let scene_id = text(args, "sceneId")?;
    let mut scene = read::<Scene>(state, &[EXT, activity.id, "scenes", scene_id])?
        .ok_or_else(|| RuleError::bad_request("争锋频道会话不存在"))?;
    if let Some(response) = scene.response {
        return Ok(response);
    }
    if scene.battle.is_none() {
        return Err(RuleError::bad_request("争锋频道会话尚未开战"));
    }
    let progress = scene
        .result
        .take()
        .ok_or_else(|| RuleError::bad_request("争锋频道会话尚未结算"))?;
    let mode = configured_mode(state, activity, &scene.mode_id)?;
    let uid = player_id(state)?;
    let response = settle::apply(state, package, now, activity, &mode, &progress, &uid)?;
    scene.response = Some(response.clone());
    save_scene(state, activity.id, scene_id, now, scene)?;
    Ok(response)
}

fn load_scene(
    state: &mut PlayerState,
    activity: &str,
    scene_id: &str,
    mode_id: &str,
) -> Result<Scene, RuleError> {
    let scene =
        read::<Scene>(state, &[EXT, activity, "scenes", scene_id])?.unwrap_or_else(|| Scene {
            mode_id: mode_id.to_owned(),
            ..Scene::default()
        });
    if scene.mode_id != mode_id {
        return Err(RuleError::bad_request("争锋频道会话模式不匹配"));
    }
    Ok(scene)
}

fn save_scene(
    state: &mut PlayerState,
    activity: &str,
    scene_id: &str,
    now: i64,
    mut scene: Scene,
) -> Result<(), RuleError> {
    scene.updated_at = now;
    ext_set(state, &[EXT, activity, "scenes", scene_id], encode(&scene)?)?;
    let keys = state
        .object_keys(&[crate::ext::EXT, EXT, activity, "scenes"])
        .unwrap_or_default();
    let excess = keys.len().saturating_sub(RETAINED_SCENES);
    if excess > 0 {
        let mut previous: Vec<_> = keys
            .into_iter()
            .filter(|key| key != scene_id)
            .map(|key| {
                let timestamp =
                    ext_get_i64(state, &[EXT, activity, "scenes", &key, "updated_at"]).unwrap_or(0);
                (timestamp, key)
            })
            .collect();
        previous.sort_unstable();
        for (_, key) in previous.into_iter().take(excess) {
            ext_remove(state, &[EXT, activity, "scenes", &key])?;
        }
    }
    Ok(())
}

fn new_battle(
    state: &mut PlayerState,
    now: i64,
    mode: &Mode,
    stage: &str,
    args: &Value,
) -> Result<Battle, RuleError> {
    Ok(Battle {
        id: text(args, "battleId")?.to_owned(),
        mode_id: mode.mode_id.clone(),
        stage_id: stage.to_owned(),
        login_time: crate::battle::report::login_time_of(state),
        started_at: now,
    })
}

fn report_matches(battle: &Battle, data: &str) -> bool {
    crate::battle::report::decrypt_battle_data(data, battle.login_time)
        .ok()
        .is_some_and(|report| {
            report.get("battleId").and_then(Value::as_str) == Some(&battle.id)
                && report
                    .get("stageId")
                    .and_then(Value::as_str)
                    .is_none_or(|id| id == battle.stage_id)
        })
}

fn start_response(id: &str) -> Value {
    json!({"result":0,"battleId":id,"apFailReturn":0,"isApProtect":0,
        "inApProtectPeriod":false,"notifyPowerScoreNotEnoughIfFailed":false})
}

fn player_id(state: &mut PlayerState) -> Result<String, RuleError> {
    state
        .get_str(&["status", "uid"])
        .ok_or_else(|| RuleError::internal("玩家缺少 UID"))
}

fn claim(
    state: &mut PlayerState,
    package: &Package,
    activity: Activity<'_>,
    now: i64,
    id: Option<&str>,
) -> Result<Value, RuleError> {
    let milestones = activity
        .milestones(package)
        .ok_or_else(|| RuleError::internal("争锋频道缺少计划奖励配置"))?;
    let path = ["activity", TYPE, activity.id, "milestone", "got"];
    let mut got = state
        .get(&path)
        .filter(|value| !value.is_null())
        .map(serde_json::from_value::<Vec<String>>)
        .transpose()
        .map_err(|_| RuleError::internal("争锋频道奖励记录无效"))?
        .unwrap_or_default();
    let point = state
        .get_i64(&["activity", TYPE, activity.id, "milestone", "point"])
        .unwrap_or(0);
    let eligible = |row: &content::Milestone| now >= row.available_at && point >= row.points;
    if id.is_some_and(|id| !milestones.iter().any(|row| row.id == id && eligible(row))) {
        return Err(RuleError::bad_request("争锋频道奖励尚未开放或积分不足"));
    }
    let (ids, rewards): (Vec<_>, Vec<_>) = milestones
        .into_iter()
        .filter(|row| eligible(row) && id.is_none_or(|id| row.id == id) && !got.contains(&row.id))
        .map(|row| (row.id, row.reward))
        .unzip();
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if !ids.is_empty() {
        got.extend(ids.iter().cloned());
        state.set_value(&path, json!(got))?;
        crate::medal_progress::settle_ungrouped_activity_medals(state, package, now, activity.id)?;
    }
    Ok(if id.is_some() {
        json!({"items":items})
    } else {
        json!({"items":items,"milestoneList":ids})
    })
}

fn encode(value: &impl Serialize) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(|error| RuleError::internal(error.to_string()))
}

fn read<T: DeserializeOwned>(
    state: &mut PlayerState,
    path: &[&str],
) -> Result<Option<T>, RuleError> {
    ext_get(state, path)
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| RuleError::internal(error.to_string()))
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, RuleError> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("{name} 必须是非空字符串")))
}
