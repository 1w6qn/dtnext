use dtnext_rules_core::prelude::*;
use crate::{
    ext::{ext_get, ext_remove, ext_set},
    GrantedItem, RuleError,
};

use super::super::multiplay_battle::{
    self, increment, string, GUIDE_PENDING, GUIDE_RECEIPT, MULTI_PENDING, MULTI_RECEIPT,
};
use super::{
    content::{self, Content, Difficulty, Mode, Project},
    entered, progression, refresh, stage_score, EXT, ID, ROOT,
};

pub(super) fn start(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    uid: &str,
    now: i64,
    args: &Value,
    training: bool,
) -> RuleResult<Value> {
    let blocked = || json!({"result":1,"battleId":""});
    let (pending_key, scene, partner) = if training {
        (GUIDE_PENDING, "", "")
    } else {
        let scene = string(args, "sceneId")?;
        if args.get("stageId").is_none() {
            // 会话已结束时网关只传对局 ID，允许取回原战斗号，不再创建战斗。
            return match ext_get(state, &[EXT, MULTI_PENDING]).filter(|row| row["sceneId"] == scene) {
                Some(row) => Ok(json!({"result":0,"battleId":string(&row, "battleId")?})),
                None => Ok(blocked()),
            };
        }
        let partner = string(args, "partnerUid")?;
        if partner == uid {
            return Ok(blocked());
        }
        (MULTI_PENDING, scene, partner)
    };
    let stage = string(args, "stageId")?;
    let (mode_id, mode) = stage_mode(data, stage)?;
    let window =
        content::window(package).or_bad_request("罗德岛促融共竞未开放")?;
    if !(window.start..=window.end).contains(&now)
        || !entered(state)
        || !data.stage_open(package, stage, now)
        || training != (mode.difficulty == Difficulty::Training)
        || !data.mode_unlocked(state, mode_id)
        || (!training && args["modeId"] != mode_id)
    {
        return Ok(blocked());
    }

    let login_time = dtnext_rules_core::report::login_time_of(state);
    if let Some(pending) = ext_get(state, &[EXT, pending_key]) {
        let same = if training {
            pending["stageId"] == stage && pending["loginTime"] == login_time
        } else {
            pending["sceneId"] == scene
                && pending["stageId"] == stage
                && pending["partnerUid"] == partner
        };
        if same {
            return Ok(json!({"result":0,"battleId":string(&pending, "battleId")?}));
        }
    }
    if !training && ext_get(state, &[EXT, MULTI_RECEIPT]).is_some_and(|row| row["sceneId"] == scene)
    {
        return Ok(blocked());
    }

    let battle_id = multiplay_battle::next_battle_id(state, EXT, uid)?;
    let pending = json!({
        "battleId":battle_id,"stageId":stage,"modeId":mode_id,"sceneId":scene,
        "partnerUid":partner,"loginTime":login_time,"startTs":now,
        "mentor":args["mentor"]==true,"randomStage":args["randomStage"]==true,
    });

    let path = [ROOT[0], ROOT[1], ROOT[2], "stage", stage, "startTimes"];
    increment(state, &path)?;
    ext_set(state, &[EXT, pending_key], pending)?;
    Ok(json!({"result":0,"battleId":battle_id}))
}

fn stage_mode<'a>(data: &'a Content, stage: &str) -> RuleResult<(&'a str, &'a Mode)> {
    let entry = data
        .map_datas
        .get(stage).or_bad_request("未知的促融共竞关卡")?;
    let mode = data
        .map_type_datas
        .get(&entry.mode_id).or_internal("促融共竞关卡缺少项目配置")?;
    Ok((&entry.mode_id, mode))
}

pub(super) fn finish_training(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let encrypted = string(args, "data")?;
    multiplay_battle::finish_training(
        state, &[EXT, GUIDE_PENDING], &[EXT, GUIDE_RECEIPT], encrypted,
        |pending| pending_finish(pending, package, now),
        |state, pending| {
            let report = multiplay_battle::matching_report(pending, encrypted)
                .or_bad_request("促融共竞教学战报与开局记录不符")?;
            RuleError::reject_if(multiplay_battle::has_cheat_flag(&report, args), "促融共竞教学战报校验失败")?;

            let stage = string(pending, "stageId")?;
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
                result_info,
                &Value::Null,
                false,
                progression::StageAward::default(),
            );
            Ok((settlement, first))
        },
    )
}

pub(super) fn finish_multi(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    now: i64,
    args: &Value,
    action: super::Action,
) -> RuleResult<Value> {
    let scene = args["sceneId"].as_str();
    let pending_path = [EXT, MULTI_PENDING];
    let receipt_path = [EXT, MULTI_RECEIPT];
    let pending = ext_get(state, &pending_path);
    if let Some(response) = multiplay_battle::cached_multi_response(
        state,
        &receipt_path,
        pending.as_ref(),
        scene,
        (action == super::Action::BattleFinish).then_some(ID),
    )? {
        return Ok(response);
    }
    let notices = crate::system_push::RequestNotices::capture(state);
    let pending = pending_finish(pending, package, now)?;
    let scene = scene
        .filter(|scene| pending["sceneId"] == *scene).or_bad_request("促融共竞结算与对局不符")?;
    let stage = string(&pending, "stageId")?;
    let (_, mode) = stage_mode(data, stage)?;
    let outcome = &args["outcome"];
    let gave_up = outcome["earlyQuit"] == true;
    RuleError::reject_if(!outcome["win"].is_boolean(), "无效的促融共竞对局结果")?;
    let result = Score::read(data, mode, &outcome["resultInfo"], gave_up)?;
    let previous = stage_score(state, stage);
    let award = if mode.project == Project::Normal {
        progression::stage_rewards(
            state,
            data,
            stage,
            result.score,
            pending["randomStage"] == true,
            gave_up,
        )?
    } else {
        progression::StageAward::default()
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
    let medals = crate::medal_progress::settle_ungrouped_medals(state, package, now, ID)?;
    let settlement = result.response(
        previous,
        gave_up,
        &outcome["resultInfo"],
        outcome,
        args["isFriend"] == true,
        award,
    );
    let mut response = multiplay_battle::save_match(
        state, &receipt_path, scene, &pending["partnerUid"], settlement, medals,
    )?;
    notices.finish_scene(state, ID, scene, action == super::Action::RecordOutcome, &mut response)?;
    ext_remove(state, &pending_path)?;
    Ok(response)
}

fn pending_finish(pending: Option<Value>, package: &Package, now: i64) -> RuleResult<Value> {
    let window =
        content::window(package).or_bad_request("罗德岛促融共竞未开放")?;
    pending
        .filter(|pending| {
            pending["startTs"].as_i64().is_some_and(|start| {
                (window.start..=window.end).contains(&start)
                    && start <= now
                    && now <= window.reward_end
            })
        }).or_bad_request("没有待结算的促融共竞比赛")
}

fn save_stage(state: &mut PlayerState, stage: &str, score: i64) -> RuleResult {
    state.set_i64(&[ROOT[0], ROOT[1], ROOT[2], "stage", stage, "score"], score)?;
    increment(
        state,
        &[ROOT[0], ROOT[1], ROOT[2], "stage", stage, "completeTimes"],
    )
}

fn first_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    complete: bool,
) -> RuleResult<Option<GrantedItem>> {
    let cleared = [EXT, "firstClear", stage];
    if !complete || ext_get(state, &cleared) == Some(Value::Bool(true)) {
        return Ok(None);
    }
    let reward = multiplay_battle::grant_first_clear(state, package, now, stage)?;
    if reward.is_some() {
        ext_set(state, &cleared, json!(true))?;
    }
    Ok(reward)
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
    fn read(data: &Content, mode: &Mode, result: &Value, gave_up: bool) -> RuleResult<Self> {
        let bad_result = || RuleError::bad_request("无效的促融共竞项目成绩");
        let (score, detail) = match mode.project {
            Project::Normal => {
                let targets: &[Value] = if gave_up {
                    &[]
                } else {
                    result["targets"]
                        .as_array()
                        .filter(|targets| targets.len() <= 3)
                        .ok_or_else(bad_result)?
                };
                let fail = result["fail"].i64_or_zero();
                let mut progress = Vec::with_capacity(3);
                let mut completed = 0;
                for target in targets {
                    let complete = target["complete"].as_bool().ok_or_else(bad_result)?;
                    completed += i64::from(complete);
                    let values = target["progress"].as_array().ok_or_else(bad_result)?;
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

    fn response(
        self,
        previous: i64,
        gave_up: bool,
        result_info: &Value,
        outcome: &Value,
        is_friend: bool,
        award: progression::StageAward<'_>,
    ) -> Value {
        let mut response = json!({
            "result":i64::from(gave_up),"mateQuit":outcome["mateQuit"]==true,
            "normal":null,"football":null,"defence":null,
            "newRecord":!gave_up && self.score > previous,
            "comment":result_labels(&outcome["comment"], &result_info["comment"]),
            "buff":result_labels(&outcome["buff"], &result_info["buffId"]),"isFriend":is_friend,
        });
        let mut detail = self.detail;
        if self.project == Project::Normal {
            detail["reward"] = json!(award.reward);
            detail["milestoneAdd"] = json!(award.milestone_add);
            detail["completeDailyMission"] = json!(award.complete_daily_mission);
            detail["hasDailyProcess"] = json!(award.has_daily_process);
        }
        response[project_key(self.project)] = detail;
        response
    }
}

fn goal_value(value: &Value) -> RuleResult<i64> {
    value
        .as_i64()
        .filter(|value| (0..=i64::from(i32::MAX)).contains(value)).or_bad_request("无效的促融共竞进球数")
}

fn progress_value(value: &Value) -> Option<(String, f64)> {
    if let Some(number) = value.as_f64().filter(|number| number.is_finite()) {
        return Some((number.to_string(), number));
    }
    let text = value.as_str()?;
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
    json!({
        "mine": value["mine"].as_str().or_else(|| own_result.as_str()).unwrap_or(""),
        "mate": value["mate"].as_str().unwrap_or(""),
    })
}
