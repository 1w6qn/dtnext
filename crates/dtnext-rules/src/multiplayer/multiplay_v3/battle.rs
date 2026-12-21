use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{
    ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64},
    GrantedItem, RuleError,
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
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let blocked = || json!({"result":1,"battleId":""});
    let key = if guide { GUIDE_PENDING } else { MULTI_PENDING };
    let pending = ext_get(state, &[EXT, id, key]);
    let scene = if guide { "" } else { string(args, "sceneId")? };
    if !guide {
        if let Some(pending) = pending.as_ref().filter(|row| row["sceneId"] == scene) {
            return Ok(json!({"result":0,"battleId":string(pending, "battleId")?}));
        }
        if ext_get(state, &[EXT, id, MULTI_RECEIPT]).is_some_and(|row| row["sceneId"] == scene) {
            return Ok(blocked());
        }
    }
    let Some(stage) = args["stageId"]
        .as_str()
        .filter(|stage| season.stage_open(stage, now))
    else {
        return Ok(blocked());
    };
    let mode = string(&season.data["MapDataDict"][stage], "ModeId")?;
    let training = season.data["MapTypeDataDict"][mode]["Difficulty"] == "TRAINING";
    if !mode_unlocked(state, season, mode, now)
        || guide != training
        || (!guide
            && (args["modeId"] != mode
                || args["partnerUid"]
                    .as_str()
                    .is_none_or(|partner| partner == uid || partner.is_empty())))
    {
        return Ok(blocked());
    }
    let login_time = dtnext_rules_core::report::login_time_of(state);
    if let Some(pending) =
        pending.filter(|row| guide && row["stageId"] == stage && row["loginTime"] == login_time)
    {
        return Ok(json!({"result":0,"battleId":string(&pending, "battleId")?}));
    }
    let battle_id = multiplay_battle::next_battle_id(state, EXT, uid)?;
    let pending = json!({"battleId":battle_id,"stageId":stage,"modeId":mode,"sceneId":scene,
        "partnerUid":args["partnerUid"],"loginTime":login_time,"startTs":now,
        "mentor":args["mentor"],"reverse":args["reverse"]});
    update_stage(state, id, stage, |entry| {
        entry["startTimes"] = json!(number(entry, "startTimes").saturating_add(1));
        if !guide {
            entry["matchTimes"] = json!(number(entry, "matchTimes").saturating_add(1));
        }
    })?;
    ext_set(state, &[EXT, id, key], pending)?;
    Ok(json!({"result":0,"battleId":battle_id}))
}

fn update_stage(
    state: &mut PlayerState,
    id: &str,
    stage: &str,
    update: impl FnOnce(&mut Value),
) -> Result<(), RuleError> {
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
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let encrypted = args["data"]
        .as_str()
        .ok_or_else(|| RuleError::bad_request("缺少促融共竞训练战报"))?;
    let receipt_path = [EXT, id, GUIDE_RECEIPT];
    let pending_path = [EXT, id, GUIDE_PENDING];
    if let Some(response) =
        multiplay_battle::cached_training_response(state, &receipt_path, encrypted)
    {
        return Ok(response);
    }
    let pending = ext_get(state, &pending_path)
        .ok_or_else(|| RuleError::bad_request("没有待结算的促融共竞训练"))?;
    let report = multiplay_battle::matching_report(&pending, encrypted)
        .filter(|_| {
            pending["startTs"]
                .as_i64()
                .is_some_and(|start| start <= now)
        })
        .ok_or_else(|| RuleError::bad_request("促融共竞训练战报与开战记录不匹配"))?;
    if multiplay_battle::has_cheat_flag(&report, args) {
        return Err(RuleError::bad_request("促融共竞训练战报校验失败"));
    }
    let stage = string(&pending, "stageId")?;
    let mode_id = string(&pending, "modeId")?;
    let mode = &season.data["MapTypeDataDict"][mode_id];
    let mode_type = string(mode, "Mode")?;
    let give_up = args["giveUp"] == true;
    let won = !give_up && number(&report, "completeState") >= 2;
    let kind = mode_type.to_ascii_lowercase();
    let old_star = stage_value(state, id, stage, "star");
    let old_score = stage_value(state, id, stage, "exScore");
    let mut result = read_result(
        season,
        mode_type,
        "TRAINING",
        &args[&kind],
        old_star,
        old_score,
        give_up,
    )?;
    if won && result.stars == 0 {
        result.stars = 1;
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
    multiplay_battle::save_training_response(
        state,
        &pending_path,
        &receipt_path,
        pending,
        data,
        first,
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
) -> Result<(Value, Option<&'a str>), RuleError> {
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
        .ok_or_else(|| RuleError::bad_request("促融共竞对局尚无可结算记录"))?;
    let scene = scene
        .filter(|scene| pending["sceneId"] == *scene)
        .ok_or_else(|| RuleError::bad_request("促融共竞结算与对局不符"))?;
    let outcome = &args["outcome"];
    let oprt = number(outcome, "oprt");
    let early_quit = outcome["earlyQuit"] == true;
    if (!early_quit && !matches!(oprt, 0 | 1)) || !outcome["win"].is_boolean() {
        return Err(RuleError::bad_request("促融共竞对局结果无效"));
    }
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
        difficulty,
        &outcome["resultInfo"],
        old_star,
        old_score,
        early_quit,
    )?;
    let stats = &outcome["battleStats"]["stats"];
    let reverse = pending["reverse"] == true;
    let mentor = pending["mentor"] == true;
    let completed_match = difficulty != "TRAINING" && !early_quit;
    if completed_match {
        let (coop, share) = crate::team_quest::progress::read(state, id);
        let won = outcome["win"] == true;
        let events = &stats["extraBattleInfo"];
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
        increment(
            state,
            &["activity", FAMILY, id, "collection", "info", "finishCnt"],
        )?;
        if mentor {
            increment(
                state,
                &["activity", FAMILY, id, "collection", "info", "mentorCnt"],
            )?;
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
            stats,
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
    let response = json!({"data":data});
    let receipt = json!({"sceneId":scene,"partnerUid":partner,"response":response});
    ext_set(state, &receipt_path, receipt)?;
    crate::system_push::enqueue_medals(state, medals)?;
    ext_remove(state, &pending_path)?;
    Ok((response, Some(scene)))
}

fn save_stage(
    state: &mut PlayerState,
    id: &str,
    stage: &str,
    stars: i64,
    score: i64,
) -> Result<(), RuleError> {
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
) -> Result<Option<GrantedItem>, RuleError> {
    if previous < 3 && stars >= 3 {
        multiplay_battle::grant_first_clear(state, package, now, stage)
    } else {
        Ok(None)
    }
}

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

fn read_result(
    season: &Season,
    mode: &str,
    difficulty: &str,
    data: &Value,
    old_star: i64,
    old_score: i64,
    give_up: bool,
) -> Result<ResultData, RuleError> {
    if !data.is_object() && !give_up {
        return Err(RuleError::bad_request("促融共竞战报缺少项目结果"));
    }
    let mut result = ResultData {
        stars: 0,
        score: 0,
        wave: 0,
        damage: 0,
        goals: 0,
        mode_data: Value::Null,
    };
    let attained = |value, targets: [i64; 3]| -> i64 {
        targets
            .into_iter()
            .filter(|&target| value >= target)
            .count() as i64
    };
    match mode {
        "NORMAL" => {
            let targets = data["targets"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let fail = number(data, "fail");
            result.stars = (targets
                .iter()
                .take(3)
                .filter(|target| target["complete"] == true)
                .count() as i64
                - i64::from(fail >= 2))
            .max(0);
            let targets: Vec<_> = targets.iter().take(3).map(|target| {
                let show = target["progress"].as_array().cloned().unwrap_or_default();
                let numeric = |index| show.get(index).and_then(|value: &Value| {
                    let text = value.as_str()?.trim();
                    let value = text.trim_end_matches('%').trim().parse::<f64>().ok()?;
                    value.is_finite().then_some(value)
                }).unwrap_or(0.0);
                let values = [numeric(0), numeric(1)];
                json!({"complete":target["complete"]==true,"progressShow":show,"progressValue":values})
            }).collect();
            result.mode_data =
                json!({"failTip":fail>=2,"targets":targets,"newStar":result.stars>old_star});
        }
        "FOOTBALL" => {
            let [mine, other] = [0, 1].map(|i| data["goal"][i].as_i64().unwrap_or(0).max(0));
            result.goals = mine;
            result.score = mine.saturating_sub(other).max(0);
            result.stars = attained(result.score, [1, 2, 4]);
            result.mode_data =
                json!({"goalMine":mine,"goalOther":other,"newGoal":result.score>old_score});
        }
        "DEFENCE" => {
            let thresholds = match (season.id.as_str(), difficulty) {
                ("act2multi", "ORDINARY") => [1, 2, 4],
                (_, "TRAINING") => [1, 2, 3],
                _ => [3, 5, 7],
            };
            result.wave = number(data, "wave").clamp(0, 7);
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
            let thresholds = match difficulty {
                "DIFFICULTY" => [3000, 6000, 12000],
                "EXTREMELY" => [4000, 7000, 13000],
                _ => [1000, 2000, 4000],
            };
            result.score = number(data, "score").max(0);
            result.stars = attained(result.score, thresholds);
            result.mode_data = json!({"score":result.score,"newScore":result.score>old_score});
        }
        _ => return Err(RuleError::internal("未知的促融共竞项目")),
    }
    if give_up {
        result.stars = 0;
        result.score = 0;
    }
    Ok(result)
}
