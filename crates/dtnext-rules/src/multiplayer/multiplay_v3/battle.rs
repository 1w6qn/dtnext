use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{
    RuleError,
    ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64},
};

use super::{EXT, FAMILY, Season, mode_unlocked, number, progression, stage_value, string};

pub(super) fn start(
    state: &mut PlayerState,
    uid: &str,
    season: &Season,
    now: i64,
    args: &Value,
    guide: bool,
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let key = if guide {
        "guidePending"
    } else {
        "multiPending"
    };
    let pending = ext_get(state, &[EXT, id, key]).unwrap_or_default();
    let scene = if guide { "" } else { string(args, "sceneId")? };
    if !guide {
        if pending["sceneId"] == scene {
            return Ok(json!({"result":0,"battleId":pending["battleId"]}));
        }
        if ext_get(state, &[EXT, id, "multiReceipt"])
            .is_some_and(|receipt| receipt["sceneId"] == scene)
        {
            return Ok(json!({"result":1,"battleId":""}));
        }
    }
    let Some(stage) = args["stageId"]
        .as_str()
        .filter(|stage| season.stage_open(stage, now))
    else {
        return Ok(json!({"result":1,"battleId":""}));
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
        return Ok(json!({"result":1,"battleId":""}));
    }
    let login_time = crate::tower::login_time_of(state);
    if guide && pending["stageId"] == stage && pending["loginTime"].as_i64() == Some(login_time) {
        return Ok(json!({"result":0,"battleId":pending["battleId"]}));
    }
    let sequence = ext_get_i64(state, &[EXT, "sequence"])
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("促融共竞战斗序号超限"))?;
    let battle_id = format!("multiplayV3:{uid}:{sequence}");
    let pending = json!({"battleId":battle_id,"stageId":stage,"modeId":mode,"sceneId":scene,
        "partnerUid":args["partnerUid"],"loginTime":login_time,"startTs":now,
        "mentor":args["mentor"],"reverse":args["reverse"]});
    update_stage(state, id, stage, |entry| {
        entry["startTimes"] = json!(number(entry, "startTimes").saturating_add(1));
        if !guide {
            entry["matchTimes"] = json!(number(entry, "matchTimes").saturating_add(1));
        }
    })?;
    ext_set_i64(state, &[EXT, "sequence"], sequence)?;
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
    let mut stage = state.get(&path).filter(Value::is_object).unwrap_or_else(
        || json!({"star":0,"exScore":0,"matchTimes":0,"startTimes":0,"finishTimes":0}),
    );
    update(&mut stage);
    state.set_value(&path, stage)?;
    Ok(())
}

fn report_for(record: &Value, encrypted: &str) -> Option<Value> {
    let report =
        crate::tower::decrypt_battle_data(encrypted, record["loginTime"].as_i64()?).ok()?;
    let (battle_id, rank, _) = crate::battle::report_fields(&report);
    (record["battleId"].as_str() == Some(battle_id.as_str())
        && (1..=3).contains(&rank)
        && report["stageId"]
            .as_str()
            .is_none_or(|id| record["stageId"] == id))
    .then_some(report)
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
    let receipt = ext_get(state, &[EXT, id, "guideReceipt"]);
    if let Some(receipt) = receipt.filter(|receipt| report_for(receipt, encrypted).is_some()) {
        return Ok(receipt["response"].clone());
    }
    let mut pending = ext_get(state, &[EXT, id, "guidePending"])
        .ok_or_else(|| RuleError::bad_request("没有待结算的促融共竞训练"))?;
    let report = report_for(&pending, encrypted)
        .filter(|_| now >= number(&pending, "startTs"))
        .ok_or_else(|| RuleError::bad_request("促融共竞训练战报与开战记录不匹配"))?;
    if [&report["battleData"], &args["battleData"]]
        .into_iter()
        .any(|data| {
            data["isCheat"]
                .as_str()
                .is_some_and(|flag| !flag.is_empty() && flag != "0")
                || data["isCheat"].as_bool() == Some(true)
                || data["isCheat"].as_i64().is_some_and(|flag| flag != 0)
        })
    {
        return Err(RuleError::bad_request("促融共竞训练战报校验失败"));
    }
    let stage = string(&pending, "stageId")?;
    let mode_id = string(&pending, "modeId")?;
    let mode = &season.data["MapTypeDataDict"][mode_id];
    let mode_type = string(mode, "Mode")?;
    let give_up = args["giveUp"].as_bool() == Some(true);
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
        false,
        false,
        false,
        false,
        "",
        json!({"item":[],"milestoneAdd":0,"gainDailyReward":false}),
    );
    let response = json!({"result":0,"data":data,"rewards":[],"unusualRewards":[],
        "additionalRewards":[],"overrideRewards":[],"diamondMaterialRewards":first,
        "furnitureRewards":[],"itemReturn":[],"apFailReturn":0});
    pending["response"] = response.clone();
    ext_set(state, &[EXT, id, "guideReceipt"], pending)?;
    ext_remove(state, &[EXT, id, "guidePending"])?;
    Ok(response)
}

pub(super) fn finish_multi(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    season: &Season,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let pending = ext_get(state, &[EXT, id, "multiPending"]).unwrap_or_default();
    let scene = args["sceneId"].as_str();
    if let Some(previous) = ext_get(state, &[EXT, id, "multiReceipt"]).filter(|record| {
        scene.is_some_and(|scene| record["sceneId"] == scene)
            || (scene.is_none() && pending.is_null())
    }) {
        return Ok(previous["response"].clone());
    }
    if !scene.is_some_and(|scene| pending["sceneId"] == scene)
        || now < number(&pending, "startTs")
        || !args["outcome"].is_object()
    {
        return Err(RuleError::bad_request("促融共竞对局尚无可结算记录"));
    }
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
    let reverse = pending["reverse"].as_bool() == Some(true);
    let mentor = pending["mentor"].as_bool() == Some(true);
    if difficulty != "TRAINING" && !early_quit {
        let (coop, share) = crate::team_quest::progress::read(state, id);
        let collection = ["activity", FAMILY, id, "collection", "info"];
        let finish = [
            collection[0],
            collection[1],
            collection[2],
            collection[3],
            collection[4],
            "finishCnt",
        ];
        let assisted = [
            collection[0],
            collection[1],
            collection[2],
            collection[3],
            collection[4],
            "mentorCnt",
        ];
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
        let count = state.get_i64(&finish).unwrap_or(0).saturating_add(1);
        state.set_i64(&finish, count)?;
        if mentor {
            let count = state.get_i64(&assisted).unwrap_or(0).saturating_add(1);
            state.set_i64(&assisted, count)?;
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
    if let Some(items) = reward["item"].as_array_mut() {
        items.extend(first);
    }
    progression::buff_stars(state, season, result.stars)?;
    let scene = scene.expect("validated scene id");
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
    if difficulty != "TRAINING" && !early_quit {
        crate::mission::record_multiplay_v3_battle(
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
    progression::medals(state, package, season, now)?;
    state.set_value(
        &["activity", FAMILY, id, "scene", "lastMate"],
        json!([partner]),
    )?;
    let data = result.response(
        &kind,
        now,
        early_quit,
        outcome["mateQuit"] == true,
        true,
        args["isFriend"] == true,
        reverse,
        photo.as_deref().unwrap_or_default(),
        reward,
    );
    let response = json!({"data":data});
    ext_set(
        state,
        &[EXT, id, "multiReceipt"],
        json!({"sceneId":scene,"partnerUid":partner,"response":response}),
    )?;
    ext_remove(state, &[EXT, id, "multiPending"])?;
    Ok(response)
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
) -> Result<Vec<Value>, RuleError> {
    let count = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.i64("DiamondOnceDrop"))
        .unwrap_or(0);
    if count <= 0 || previous >= 3 || stars < 3 {
        return Ok(Vec::new());
    }
    let reward = crate::grant::RewardBundle::new("4002", count, "DIAMOND");
    crate::grant::grant_reward(state, Some(package), now, &reward)?;
    Ok(vec![
        json!({"id":reward.id,"count":reward.count,"type":reward.item_type}),
    ])
}

pub(super) fn recent_partner(
    state: &mut PlayerState,
    id: &str,
    args: &Value,
) -> Result<(String, String), RuleError> {
    let recent = ext_get(state, &[EXT, id, "multiReceipt"])
        .filter(|record| {
            args["sceneId"]
                .as_str()
                .is_none_or(|scene| record["sceneId"] == scene)
        })
        .ok_or_else(|| RuleError::bad_request("没有可操作的促融共竞协作者记录"))?;
    Ok((
        string(&recent, "sceneId")?.to_owned(),
        string(&recent, "partnerUid")?.to_owned(),
    ))
}

struct ResultData {
    stars: i64,
    score: i64,
    wave: i64,
    damage: i64,
    goals: i64,
    mode_data: Value,
}

impl ResultData {
    fn response(
        &self,
        kind: &str,
        now: i64,
        withdrew: bool,
        mate_quit: bool,
        same_channel: bool,
        friend: bool,
        reverse: bool,
        photo: &str,
        reward: Value,
    ) -> Value {
        let mut response = json!({"result":i64::from(withdrew),"mateQuit":mate_quit,"star":self.stars,
            "reward":reward,"sameChannel":same_channel,"isFriend":friend,"reverse":i64::from(reverse),
            "ts":now,"newPhoto":!photo.is_empty(),"newPhotoId":photo,
            "normal":null,"football":null,"defence":null,"raft":null});
        response[kind] = self.mode_data.clone();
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
            let mine = data["goal"]
                .get(0)
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0);
            let other = data["goal"]
                .get(1)
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0);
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
