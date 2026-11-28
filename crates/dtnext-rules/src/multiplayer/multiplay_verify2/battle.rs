use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{
    RuleError,
    ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64},
    grant::{RewardBundle, grant_reward},
    medal_progress::settle_ungrouped_activity_medals,
};

use super::{
    EXT, ID, ROOT,
    content::{self, Content, Difficulty, Mode, Project},
    entered, progression, refresh, stage_score,
};

const GUIDE_PENDING: &str = "guidePending";
const GUIDE_RECEIPT: &str = "guideReceipt";
const MULTI_PENDING: &str = "multiPending";
const MULTI_RECEIPT: &str = "multiReceipt";

pub(super) fn start(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    uid: &str,
    now: i64,
    args: &Value,
    training: bool,
) -> Result<Value, RuleError> {
    let blocked = || json!({"result":1,"battleId":""});
    let (pending_key, scene, partner) = if training {
        (GUIDE_PENDING, "", "")
    } else {
        let scene = required_string(args, "sceneId")?;
        let partner = required_string(args, "partnerUid")?;
        if partner == uid {
            return Ok(blocked());
        }
        (MULTI_PENDING, scene, partner)
    };
    let stage = required_string(args, "stageId")?;
    let (mode_id, mode) = stage_mode(data, stage)?;
    let window =
        content::window(package).ok_or_else(|| RuleError::bad_request("罗德岛促融共竞未开放"))?;
    if !(window.start..=window.end).contains(&now)
        || !entered(state)
        || !data.stage_open(package, stage, now)
        || training != (mode.difficulty == Difficulty::Training)
        || !data.mode_unlocked(state, mode_id)
        || (!training && args["modeId"] != mode_id)
    {
        return Ok(blocked());
    }

    let login_time = crate::tower::login_time_of(state);
    if let Some(pending) = ext_get(state, &[EXT, pending_key]) {
        let same = if training {
            pending["stageId"] == stage && pending["loginTime"] == login_time
        } else {
            pending["sceneId"] == scene
                && pending["stageId"] == stage
                && pending["partnerUid"] == partner
        };
        if same {
            return Ok(json!({"result":0,"battleId":pending["battleId"]}));
        }
    }
    if !training && ext_get(state, &[EXT, MULTI_RECEIPT]).is_some_and(|row| row["sceneId"] == scene)
    {
        return Ok(blocked());
    }

    let sequence = ext_get_i64(state, &[EXT, "sequence"])
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("促融共竞战斗序号超限"))?;
    let battle_id = format!("multiplayVerify2:{uid}:{sequence}");
    let pending = json!({
        "battleId":battle_id,"stageId":stage,"modeId":mode_id,"sceneId":scene,
        "partnerUid":partner,"loginTime":login_time,"startTs":now,
        "mentor":args["mentor"]==true,"randomStage":args["randomStage"]==true,
    });

    let path = [ROOT[0], ROOT[1], ROOT[2], "stage", stage, "startTimes"];
    increment(state, &path)?;
    ext_set_i64(state, &[EXT, "sequence"], sequence)?;
    ext_set(state, &[EXT, pending_key], pending)?;
    Ok(json!({"result":0,"battleId":battle_id}))
}

fn stage_mode<'a>(data: &'a Content, stage: &str) -> Result<(&'a str, &'a Mode), RuleError> {
    let entry = data
        .map_datas
        .get(stage)
        .ok_or_else(|| RuleError::bad_request("未知的促融共竞关卡"))?;
    let mode = data
        .map_type_datas
        .get(&entry.mode_id)
        .ok_or_else(|| RuleError::internal("促融共竞关卡缺少项目配置"))?;
    Ok((&entry.mode_id, mode))
}

fn encrypted_report(record: &Value, encrypted: &str) -> Option<Value> {
    let report =
        crate::tower::decrypt_battle_data(encrypted, record["loginTime"].as_i64()?).ok()?;
    let (battle_id, complete_state, _) = crate::battle::report_fields(&report);
    (record["battleId"].as_str() == Some(battle_id.as_str())
        && (1..=3).contains(&complete_state)
        && report["stageId"]
            .as_str()
            .is_none_or(|stage| record["stageId"] == stage))
    .then_some(report)
}

fn cheat(data: &Value) -> bool {
    let flag = &data["isCheat"];
    flag == true
        || flag.as_i64().is_some_and(|flag| flag != 0)
        || flag
            .as_str()
            .is_some_and(|flag| !flag.is_empty() && flag != "0")
}

pub(super) fn finish_training(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let encrypted = required_string(args, "data")?;
    if let Some(receipt) = ext_get(state, &[EXT, GUIDE_RECEIPT])
        .filter(|receipt| encrypted_report(receipt, encrypted).is_some())
    {
        return Ok(receipt["response"].clone());
    }
    let mut pending = pending_finish(state, package, now, GUIDE_PENDING)?;
    let report = encrypted_report(&pending, encrypted)
        .ok_or_else(|| RuleError::bad_request("促融共竞教学战报与开局记录不符"))?;
    if [args, &report]
        .into_iter()
        .any(|input| cheat(&input["battleData"]))
    {
        return Err(RuleError::bad_request("促融共竞教学战报校验失败"));
    }

    let stage = required_string(&pending, "stageId")?;
    let (_, mode) = stage_mode(data, stage)?;
    let give_up = args["giveUp"] == true;
    let result_info = &args[project_key(mode.project)];
    let result = Score::read(data, mode, result_info, give_up)?;
    let complete = !give_up
        && report["completeState"]
            .as_i64()
            .is_some_and(|rank| rank >= 3);
    let previous = stage_score(state, stage);
    let first = first_clear(
        state,
        package,
        now,
        stage,
        complete && previous < result.clear_threshold(data),
    )?;
    if !give_up {
        save_stage(state, stage, previous.max(result.score))?;
    }
    refresh(state, package, now)?;
    let settlement = result.response(
        previous,
        give_up,
        &json!({"resultInfo":result_info}),
        false,
        0,
        false,
        false,
        None,
    );
    let response = json!({
        "result":0,"data":settlement,"rewards":[],"unusualRewards":[],
        "additionalRewards":[],"overrideRewards":[],"diamondMaterialRewards":first.into_iter().collect::<Vec<_>>(),
        "furnitureRewards":[],"itemReturn":[],"apFailReturn":0,
    });
    pending["response"] = response.clone();
    ext_set(state, &[EXT, GUIDE_RECEIPT], pending)?;
    ext_remove(state, &[EXT, GUIDE_PENDING])?;
    Ok(response)
}

pub(super) fn finish_multi(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let scene = args["sceneId"].as_str();
    if let Some(receipt) = ext_get(state, &[EXT, MULTI_RECEIPT]).filter(|receipt| {
        scene.map_or_else(
            || ext_get(state, &[EXT, MULTI_PENDING]).is_none(),
            |scene| receipt["sceneId"] == scene,
        )
    }) {
        return Ok(receipt["response"].clone());
    }
    let pending = pending_finish(state, package, now, MULTI_PENDING)?;
    let scene = scene
        .filter(|scene| pending["sceneId"] == *scene)
        .ok_or_else(|| RuleError::bad_request("促融共竞结算与对局不符"))?;
    let stage = required_string(&pending, "stageId")?;
    let (_, mode) = stage_mode(data, stage)?;
    let outcome = &args["outcome"];
    let gave_up = outcome["earlyQuit"].as_bool().unwrap_or(false);
    if !outcome.is_object() || !outcome["win"].is_boolean() {
        return Err(RuleError::bad_request("无效的促融共竞对局结果"));
    }
    let result = Score::read(data, mode, &outcome["resultInfo"], gave_up)?;
    let previous = stage_score(state, stage);
    let daily = mode.project == Project::Normal && pending["randomStage"] == true && !gave_up;
    let daily_path = [ROOT[0], ROOT[1], ROOT[2], "dailyMission", "state"];
    let has_daily = daily && result.score > 0 && state.get_i64(&daily_path).unwrap_or(0) == 0;
    let (heat, earned_daily) = if !gave_up && mode.project == Project::Normal {
        progression::stage_rewards(state, data, stage, result.score, daily)?
    } else {
        (0, false)
    };
    let threshold = result.clear_threshold(data);
    first_clear(
        state,
        package,
        now,
        stage,
        !gave_up && previous < threshold && result.score >= threshold,
    )?;
    if !gave_up {
        save_stage(state, stage, previous.max(result.score))?;
        if pending["mentor"] == true {
            increment(state, &[ROOT[0], ROOT[1], ROOT[2], "match", "beMentorCnt"])?;
        }
    }
    refresh(state, package, now)?;
    let medals = settle_ungrouped_activity_medals(state, package, now, ID)?;
    let reward = stage_reward(data, stage, result.score);
    let settlement = result.response(
        previous,
        gave_up,
        outcome,
        args["isFriend"] == true,
        heat,
        earned_daily,
        has_daily,
        reward,
    );
    let mut response = json!({"data":settlement});
    if !medals.is_empty() {
        response["pushMessage"] = json!([{"path":"medalFinish","payload":{"idList":medals}}]);
    }
    ext_set(
        state,
        &[EXT, MULTI_RECEIPT],
        json!({
            "sceneId":scene,"partnerUid":pending["partnerUid"],"response":response,
        }),
    )?;
    ext_remove(state, &[EXT, MULTI_PENDING])?;
    Ok(response)
}

fn pending_finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    key: &str,
) -> Result<Value, RuleError> {
    let window =
        content::window(package).ok_or_else(|| RuleError::bad_request("罗德岛促融共竞未开放"))?;
    let pending = ext_get(state, &[EXT, key])
        .filter(|pending| {
            pending["startTs"].as_i64().is_some_and(|start| {
                (window.start..=window.end).contains(&start)
                    && start <= now
                    && now <= window.reward_end
            })
        })
        .ok_or_else(|| RuleError::bad_request("没有待结算的促融共竞比赛"))?;
    Ok(pending)
}

fn save_stage(state: &mut PlayerState, stage: &str, score: i64) -> Result<(), RuleError> {
    state.set_i64(&[ROOT[0], ROOT[1], ROOT[2], "stage", stage, "score"], score)?;
    increment(
        state,
        &[ROOT[0], ROOT[1], ROOT[2], "stage", stage, "completeTimes"],
    )
}

fn increment(state: &mut PlayerState, path: &[&str]) -> Result<(), RuleError> {
    let count = state.get_i64(path).unwrap_or(0).saturating_add(1);
    state.set_i64(path, count)?;
    Ok(())
}

fn first_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    complete: bool,
) -> Result<Option<Value>, RuleError> {
    let cleared = [EXT, "firstClear", stage];
    if !complete || ext_get(state, &cleared) == Some(Value::Bool(true)) {
        return Ok(None);
    }
    let count = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.i64("DiamondOnceDrop"))
        .unwrap_or(0);
    if count <= 0 {
        return Ok(None);
    }
    let reward = RewardBundle::new("4002", count, "DIAMOND");
    if !grant_reward(state, Some(package), now, &reward)? {
        return Err(RuleError::internal("无法发放促融共竞首通奖励"));
    }
    ext_set(state, &cleared, json!(true))?;
    Ok(Some(
        json!({"id":reward.id,"count":reward.count,"type":reward.item_type}),
    ))
}

pub(super) fn recent_partner(
    state: &mut PlayerState,
    args: &Value,
) -> Result<(String, String), RuleError> {
    let receipt = ext_get(state, &[EXT, MULTI_RECEIPT])
        .filter(|row| {
            args["sceneId"]
                .as_str()
                .is_none_or(|scene| row["sceneId"] == scene)
        })
        .ok_or_else(|| RuleError::bad_request("没有可操作的促融共竞协作者记录"))?;
    Ok((
        required_string(&receipt, "sceneId")?.to_owned(),
        required_string(&receipt, "partnerUid")?.to_owned(),
    ))
}

fn required_string<'a>(args: &'a Value, name: &str) -> Result<&'a str, RuleError> {
    args[name]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少促融共竞参数 {name}")))
}

fn project_key(project: Project) -> &'static str {
    match project {
        Project::Normal => "normal",
        Project::Football => "football",
        Project::Defence => "defence",
    }
}

struct Score {
    project: Project,
    score: i64,
    detail: Value,
}

impl Score {
    fn read(data: &Content, mode: &Mode, result: &Value, gave_up: bool) -> Result<Self, RuleError> {
        let bad_result = || RuleError::bad_request("无效的促融共竞项目成绩");
        let (score, detail) = match mode.project {
            Project::Normal => {
                let absent = Vec::new();
                let targets = if gave_up {
                    &absent
                } else {
                    result["targets"]
                        .as_array()
                        .filter(|targets| targets.len() <= 3)
                        .ok_or_else(bad_result)?
                };
                let fail = result["fail"].as_i64().unwrap_or(0);
                let mut progress = Vec::with_capacity(3);
                let mut completed = 0;
                for target in targets {
                    let complete = target["complete"].as_bool().ok_or_else(bad_result)?;
                    completed += i64::from(complete);
                    let values = target["progress"].as_array().ok_or_else(bad_result)?;
                    if values.len() > 8 {
                        return Err(bad_result());
                    }
                    let mut shown = [String::new(), String::new()];
                    let mut numeric = [0.0; 2];
                    for (index, value) in values.iter().take(2).enumerate() {
                        let (text, number) = progress_value(value).ok_or_else(bad_result)?;
                        shown[index] = text;
                        numeric[index] = number;
                    }
                    progress.push(
                        json!({"complete":complete,"progressShow":shown,"progressValue":numeric}),
                    );
                }
                progress.resize(
                    3,
                    json!({"complete":false,"progressShow":["",""],"progressValue":[0.0,0.0]}),
                );
                let score = (completed - i64::from(fail >= 2)).max(0);
                (
                    score,
                    json!({"score":score,"failTip":fail>=2,"targets":progress}),
                )
            }
            Project::Football => {
                let goal = if gave_up {
                    [0, 0]
                } else {
                    let goal = result["goal"]
                        .as_array()
                        .filter(|goal| goal.len() == 2)
                        .ok_or_else(bad_result)?;
                    [goal_value(&goal[0])?, goal_value(&goal[1])?]
                };
                (
                    (goal[0] - goal[1]).max(0),
                    json!({"goalMine":goal[0],"goalOther":goal[1]}),
                )
            }
            Project::Defence => {
                let maximum = match mode.difficulty {
                    Difficulty::Training => data.const_data.defense_tra_max,
                    Difficulty::Ordinary => data.const_data.defense_ord_max,
                    Difficulty::Difficulty => data.const_data.defense_dif_max,
                };
                let wave = if gave_up {
                    0
                } else {
                    result["wave"]
                        .as_i64()
                        .filter(|value| (0..=maximum).contains(value))
                        .ok_or_else(bad_result)?
                };
                (wave, json!({"wave":wave}))
            }
        };
        Ok(Self {
            project: mode.project,
            score,
            detail,
        })
    }

    fn clear_threshold(&self, data: &Content) -> i64 {
        match self.project {
            Project::Normal => data.const_data.normal_great_voice_star,
            Project::Football => data.const_data.football_great_voice_num,
            Project::Defence => data.const_data.defence_great_voice_wave,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn response(
        self,
        previous: i64,
        gave_up: bool,
        outcome: &Value,
        is_friend: bool,
        heat: i64,
        earned_daily: bool,
        has_daily: bool,
        reward: Option<Value>,
    ) -> Value {
        let mut response = json!({
            "result":i64::from(gave_up),"mateQuit":outcome["mateQuit"]==true,
            "normal":null,"football":null,"defence":null,
            "newRecord":!gave_up && self.score > previous,
            "comment":result_labels(&outcome["comment"], &outcome["resultInfo"]["comment"]),
            "buff":result_labels(&outcome["buff"], &outcome["resultInfo"]["buffId"]),"isFriend":is_friend,
        });
        let mut detail = self.detail;
        if self.project == Project::Normal {
            detail["reward"] = reward.unwrap_or(Value::Null);
            detail["milestoneAdd"] = json!(heat);
            detail["completeDailyMission"] = json!(earned_daily);
            detail["hasDailyProcess"] = json!(has_daily);
        }
        response[project_key(self.project)] = detail;
        response
    }
}

fn goal_value(value: &Value) -> Result<i64, RuleError> {
    value
        .as_i64()
        .filter(|value| (0..=i64::from(i32::MAX)).contains(value))
        .ok_or_else(|| RuleError::bad_request("无效的促融共竞进球数"))
}

fn stage_reward(data: &Content, stage: &str, score: i64) -> Option<Value> {
    let bundle = data
        .stage_star_reward_datas
        .get(stage)?
        .star_reward_datas
        .iter()
        .find(|reward| reward.star_num == score)?
        .rewards
        .iter()
        .find(|bundle| bundle.id == data.const_data.milestone_id && bundle.count > 0)?;
    Some(json!({"id":bundle.id,"count":bundle.count,"type":bundle.item_type}))
}

fn progress_value(value: &Value) -> Option<(String, f64)> {
    if let Some(number) = value.as_f64().filter(|number| number.is_finite()) {
        return Some((number.to_string(), number));
    }
    let text = value.as_str().filter(|text| text.len() <= 96)?;
    let number = text
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .unwrap_or(0.0);
    Some((text.to_owned(), number))
}

fn result_labels(value: &Value, own_result: &Value) -> Value {
    fn label(value: &Value) -> Option<&str> {
        value.as_str().filter(|id| id.len() <= 64)
    }
    json!({"mine":label(&value["mine"]).or_else(|| label(own_result)).unwrap_or(""),
        "mate":label(&value["mate"]).unwrap_or("")})
}
