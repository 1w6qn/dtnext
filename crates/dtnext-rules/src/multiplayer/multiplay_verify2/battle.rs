use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::window::ActivityPeriod;
use crate::{
    ext::{ext_get, ext_remove, ext_set},
    RewardBundle, RuleError,
};

use super::super::multiplay_battle::{
    self, increment, string, GUIDE_PENDING, GUIDE_RECEIPT, MULTI_PENDING, MULTI_RECEIPT,
};
use super::{
    content::{self, Content, Difficulty, Mode, Project},
    progression, refresh, stage_score, EXT, ID, ROOT,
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
    multiplay_battle::start(
        state, &[EXT], uid, now, args, training,
        |state, stage| {
            let (mode_id, mode) = stage_mode(data, stage)?;
            let open = data.stage_open(package, stage, now)
                && training == (mode.difficulty == Difficulty::Training)
                && data.mode_unlocked(state, mode_id);
            Ok(open.then_some(mode_id))
        },
        |state, stage, pending| {
            pending["randomStage"] = json!(args["randomStage"] == true);
            increment(state, &[ROOT[0], ROOT[1], ROOT[2], "stage", stage, "startTimes"])
        },
    )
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
                window.allows(ActivityPeriod::Play, start)
                    && start <= now
                    && window.allows(ActivityPeriod::Claim, now)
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
) -> RuleResult<Option<RewardBundle>> {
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
                let mut normal = multiplay_battle::normal_result(result, gave_up)?;
                normal.targets.resize_with(3, Default::default);
                (
                    normal.score,
                    json!({"score":normal.score,"failTip":normal.fail_tip,"targets":normal.targets}),
                )
            }
            Project::Football => {
                let ([mine, other], score) = multiplay_battle::football_result(result, gave_up)?;
                (score, json!({"goalMine":mine,"goalOther":other}))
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

fn result_labels(value: &Value, own_result: &Value) -> Value {
    json!({
        "mine": value["mine"].as_str().or_else(|| own_result.as_str()).unwrap_or(""),
        "mate": value["mate"].as_str().unwrap_or(""),
    })
}
