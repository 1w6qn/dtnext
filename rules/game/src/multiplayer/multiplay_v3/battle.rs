use dtnext_rules_core::prelude::*;
use crate::{
    ext::{ext_get, ext_get_i64, ext_remove, ext_set_i64},
    RewardBundle, RuleError,
};

use super::super::multiplay_battle::{
    self, increment, GUIDE_PENDING, GUIDE_RECEIPT, MULTI_PENDING, MULTI_RECEIPT,
};
use super::{mode_unlocked, number, progression, stage_value, string, Season, EXT, FAMILY};

pub(super) fn start(
    state: &mut PlayerState,
    uid: &str,
    season: &Season,
    now: i64,
    args: &Value,
    guide: bool,
) -> RuleResult<Value> {
    let id = season.id.as_str();
    multiplay_battle::start(
        state, &[EXT, id], uid, now, args, guide,
        |state, stage| {
            if !season.stage_open(stage, now) {
                return Ok(None);
            }
            let mode = string(&season.data["MapDataDict"][stage], "ModeId")?;
            let training = season.data["MapTypeDataDict"][mode]["Difficulty"] == "TRAINING";
            Ok((guide == training && mode_unlocked(state, season, mode, now)).then_some(mode))
        },
        |state, stage, pending| {
            pending["reverse"] = json!(args["reverse"] == true);
            update_stage(state, id, stage, |entry| {
                entry["startTimes"] = json!(number(entry, "startTimes").saturating_add(1));
                if !guide {
                    entry["matchTimes"] = json!(number(entry, "matchTimes").saturating_add(1));
                }
            })
        },
    )
}

fn update_stage(
    state: &mut PlayerState,
    id: &str,
    stage: &str,
    update: impl FnOnce(&mut Value),
) -> RuleResult {
    let path = ["activity", FAMILY, id, "stage", stage];
    let mut stage = match state.get(&path) {
        Some(record @ Value::Object(_)) => record,
        Some(_) => return Err(RuleError::internal("促融共竞关卡记录无效")),
        None => json!({"star":0,"exScore":0,"matchTimes":0,"startTimes":0,"finishTimes":0}),
    };
    update(&mut stage);
    state.set_value(&path, stage)?;
    Ok(())
}

pub(super) fn finish_guide(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let id = season.id.as_str();
    let encrypted = args["data"].as_str().or_bad_request("缺少促融共竞训练战报")?;
    multiplay_battle::finish_training(
        state, &[EXT, id, GUIDE_PENDING], &[EXT, id, GUIDE_RECEIPT], encrypted,
        |pending| pending.or_bad_request("没有待结算的促融共竞训练"),
        |state, pending| {
            let report = multiplay_battle::matching_report(pending, encrypted)
                .filter(|_| {
                    pending["startTs"]
                        .as_i64()
                        .is_some_and(|start| start <= now)
                }).or_bad_request("促融共竞训练战报与开战记录不匹配")?;
            RuleError::reject_if(multiplay_battle::has_cheat_flag(&report, args), "促融共竞训练战报校验失败")?;
            let stage = string(pending, "stageId")?;
            let mode_id = string(pending, "modeId")?;
            let mode = &season.data["MapTypeDataDict"][mode_id];
            let mode_type = string(mode, "Mode")?;
            let give_up = args["giveUp"] == true;
            let won = !give_up && rank_passed(number(&report, "completeState"));
            let kind = mode_type.to_ascii_lowercase();
            let old_star = stage_value(state, id, stage, "star");
            let old_score = stage_value(state, id, stage, "exScore");
            let mut result = read_result(
                season,
                mode_type,
                stage,
                &args[&kind],
                old_star,
                old_score,
                give_up,
            )?;
            if won && result.stars == 0 {
                result.stars = 1;
                if let Some(new_star) = result.mode_data.get_mut("newStar") {
                    *new_star = json!(result.stars > old_star);
                }
            }
            if !give_up {
                save_stage(state, id, stage, result.stars, result.score)?;
            }
            let first = first_clear(state, package, now, stage, old_star, result.stars)?;
            let data = result.response(
                &kind,
                now,
                give_up,
                None,
                progression::BattleRewards::default(),
            );
            Ok((data, first))
        },
    )
}

pub(super) fn finish_multi<'a>(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    season: &Season,
    now: i64,
    args: &'a Value,
    action: super::Action,
) -> RuleResult<(Value, Option<&'a str>)> {
    let id = season.id.as_str();
    let pending_path = [EXT, id, MULTI_PENDING];
    let receipt_path = [EXT, id, MULTI_RECEIPT];
    let pending = ext_get(state, &pending_path);
    let scene = args["sceneId"].as_str();
    if let Some(response) = multiplay_battle::cached_multi_response(
        state,
        &receipt_path,
        pending.as_ref(),
        scene,
        (action == super::Action::BattleFinish).then_some(id),
    )? {
        return Ok((response, None));
    }
    let pending = pending
        .filter(|row| row["startTs"].as_i64().is_some_and(|start| start <= now))
        .or_bad_request("促融共竞对局尚无可结算记录")?;
    let scene = scene
        .filter(|scene| pending["sceneId"] == *scene).or_bad_request("促融共竞结算与对局不符")?;
    let outcome = &args["outcome"];
    let oprt = number(outcome, "oprt");
    let early_quit = outcome["earlyQuit"] == true;
    RuleError::reject_if((!early_quit && !matches!(oprt, 0 | 1)) || !outcome["win"].is_boolean(), "促融共竞对局结果无效")?;
    let stage = string(&pending, "stageId")?;
    let mode_id = string(&pending, "modeId")?;
    let mode = &season.data["MapTypeDataDict"][mode_id];
    let mode_type = string(mode, "Mode")?;
    let difficulty = string(mode, "Difficulty")?;
    let kind = mode_type.to_ascii_lowercase();
    let old_star = stage_value(state, id, stage, "star");
    let old_score = stage_value(state, id, stage, "exScore");
    let result = read_result(
        season,
        mode_type,
        stage,
        &outcome["resultInfo"],
        old_star,
        old_score,
        early_quit,
    )?;
    let stats = &outcome["battleStats"]["stats"];
    let events = stats.get("extraBattleInfo").unwrap_or(stats);
    let reverse = pending["reverse"] == true;
    let mentor = pending["mentor"] == true;
    let completed_match = difficulty != "TRAINING" && !early_quit;
    if completed_match {
        let (coop, share) = crate::team_quest::progress::read(state, id);
        let won = outcome["win"] == true;
        for (metric, baseline, increase) in [
            ("games", share[0], 1),
            ("wins", coop[0], i64::from(won)),
            ("stamps", coop[1], result.stars),
            (
                "enemies",
                coop[2],
                number(stats, "killedEnemiesCnt").max(number(outcome, "killCnt")),
            ),
            (
                "raftWings",
                coop[3],
                progression::event_count(events, "coop_gain_score_enemy"),
            ),
            ("defendedWaves", coop[4], result.wave),
            ("reverseGames", coop[5], i64::from(reverse)),
            (
                "raftBlocks",
                share[1],
                progression::event_count(events, "coop_boat_build_deck"),
            ),
            ("assistedPlayers", share[5], i64::from(mentor)),
        ] {
            progression::add_stat(state, id, metric, baseline, increase)?;
        }
        increment(state, &season.collection_path("info", "finishCnt"))?;
        if mentor {
            increment(state, &season.collection_path("info", "mentorCnt"))?;
        }
    }
    if !early_quit {
        save_stage(state, id, stage, result.stars, result.score)?;
        let path = [EXT, id, "waveRecord", stage];
        if result.wave > ext_get_i64(state, &path).unwrap_or(0) {
            ext_set_i64(state, &path, result.wave)?;
        }
    }
    let mut reward =
        progression::battle_rewards(state, package, season, now, difficulty, result.stars)?;
    let first = first_clear(state, package, now, stage, old_star, result.stars)?;
    reward.item.extend(first);
    progression::buff_stars(state, season, result.stars)?;
    let partner = string(&pending, "partnerUid")?;
    let photo = if result.stars == 3 {
        super::collection::record_photo(
            state,
            uid,
            season,
            now,
            scene,
            stage,
            partner,
            &args["photoPlayers"],
        )?
    } else {
        None
    };
    if completed_match {
        super::missions::record_battle(
            state,
            package,
            now,
            id,
            stage,
            result.stars,
            result.wave,
            result.damage,
            result.goals,
            mentor,
            reverse,
            outcome["win"] == true,
            events,
        )?;
    }
    let medals = progression::medals(state, package, season, now)?;
    state.set_value(
        &["activity", FAMILY, id, "scene", "lastMate"],
        json!([partner]),
    )?;
    let team = TeamResult {
        mate_quit: outcome["mateQuit"] == true,
        friend: args["isFriend"] == true,
        reverse,
        photo,
    };
    let data = result.response(&kind, now, early_quit, Some(team), reward);
    let response = multiplay_battle::save_match(
        state, &receipt_path, scene, &pending["partnerUid"], data, medals,
    )?;
    ext_remove(state, &pending_path)?;
    Ok((response, Some(scene)))
}

fn save_stage(state: &mut PlayerState, id: &str, stage: &str, stars: i64, score: i64) -> RuleResult {
    update_stage(state, id, stage, |entry| {
        entry["star"] = json!(number(entry, "star").max(stars));
        entry["exScore"] = json!(number(entry, "exScore").max(score));
        entry["finishTimes"] = json!(number(entry, "finishTimes").saturating_add(1));
    })
}

fn first_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    previous: i64,
    stars: i64,
) -> RuleResult<Option<RewardBundle>> {
    if previous < 3 && stars >= 3 {
        multiplay_battle::grant_first_clear(state, package, now, stage)
    } else {
        Ok(None)
    }
}

#[derive(Default)]
struct ResultData {
    stars: i64,
    score: i64,
    wave: i64,
    damage: i64,
    goals: i64,
    mode_data: Value,
}

#[derive(Default)]
struct TeamResult {
    mate_quit: bool,
    friend: bool,
    reverse: bool,
    photo: Option<String>,
}

impl ResultData {
    fn response(
        self,
        kind: &str,
        now: i64,
        withdrew: bool,
        team: Option<TeamResult>,
        reward: progression::BattleRewards,
    ) -> Value {
        let same_channel = team.is_some();
        let team = team.unwrap_or_default();
        let mut response = json!({
            "result":i64::from(withdrew),"mateQuit":team.mate_quit,"star":self.stars,
            "reward":reward,"sameChannel":same_channel,"isFriend":team.friend,"reverse":i64::from(team.reverse),
            "ts":now,"newPhoto":team.photo.is_some(),"newPhotoId":team.photo.unwrap_or_default(),
            "normal":null,"football":null,"defence":null,"raft":null
        });
        response[kind] = self.mode_data;
        response
    }
}

fn stage_thresholds(season: &Season, stage: &str) -> RuleResult<[i64; 3]> {
    // V3 的分档数值只列在关卡目标描述中。两季守御训练末档均为 4，区别于全局 DefenseTraMax。
    let missions = season.data["MapDataDict"][stage]["MissionIdList"]
        .as_array().filter(|ids| ids.len() == 3).or_internal("促融共竞关卡缺少三档目标")?;
    let mut thresholds = [0; 3];
    for (threshold, id) in thresholds.iter_mut().zip(missions) {
        let id = id.as_str().or_internal("促融共竞关卡目标编号无效")?;
        let desc = season.data["TargetMissionDataDict"][id]["Description"]
            .as_str().or_internal("促融共竞关卡目标缺少描述")?;
        let mut numbers = desc.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
        *threshold = numbers.next().and_then(|s| s.parse::<i64>().ok())
            .filter(|&value| value > 0 && numbers.next().is_none())
            .ok_or_else(|| RuleError::internal(format!("促融共竞关卡目标 {id} 缺少明确的数值")))?;
    }
    Ok(thresholds)
}

fn read_result(
    season: &Season,
    mode: &str,
    stage: &str,
    data: &Value,
    old_star: i64,
    old_score: i64,
    give_up: bool,
) -> RuleResult<ResultData> {
    RuleError::reject_if(!data.is_object() && !give_up, "促融共竞战报缺少项目结果")?;
    let mut result = ResultData::default();
    let attained = |value, targets: [i64; 3]| -> i64 {
        targets
            .into_iter()
            .filter(|&target| value >= target)
            .count() as i64
    };
    match mode {
        "NORMAL" => {
            let normal = multiplay_battle::normal_result(data, give_up)?;
            result.stars = normal.score;
            result.mode_data = json!({
                "failTip":normal.fail_tip,"targets":normal.targets,"newStar":result.stars>old_star,
            });
        }
        "FOOTBALL" => {
            let ([mine, other], score) = multiplay_battle::football_result(data, give_up)?;
            result.goals = mine;
            result.score = score;
            result.stars = attained(score, stage_thresholds(season, stage)?);
            result.mode_data =
                json!({"goalMine":mine,"goalOther":other,"newGoal":result.score>old_score});
        }
        "DEFENCE" => {
            let thresholds = stage_thresholds(season, stage)?;
            let data = if give_up { &Value::Null } else { data };
            result.wave = number(data, "wave").clamp(0, thresholds[2]);
            result.damage = number(data, "damage").max(0);
            result.score = result.damage;
            result.stars = attained(result.wave, thresholds);
            let targets: Vec<_> = thresholds.into_iter().map(|target| {
                json!({"complete":result.wave>=target,"progressValue":[result.wave,target]})
            }).collect();
            result.mode_data = json!({"damage":result.damage,"damagePct":number(data,"damagePct").clamp(0,100),
                "bossKill":data["bossKill"]==true,"targets":targets,"newStar":result.stars>old_star,"newDamage":result.damage>old_score});
        }
        "RAFT" => {
            result.score = if give_up { 0 } else { number(data, "score").max(0) };
            result.stars = attained(result.score, stage_thresholds(season, stage)?);
            result.mode_data = json!({"score":result.score,"newScore":result.score>old_score});
        }
        _ => return Err(RuleError::internal("未知的促融共竞项目")),
    }
    Ok(result)
}
