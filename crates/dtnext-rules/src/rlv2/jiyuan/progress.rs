//! 界园常规行动、游览者列表与深入探索的局外进度。
use super::super::*;
use crate::grant::{grant_rewards_with_chars, RewardBundle};

pub(in crate::rlv2) const THEME: &str = "rogue_5";
const OUTER: &[&str] = &["rlv2", "outer", THEME];

fn difficulty<'a>(detail: &Record<'a>, mode: &str, grade: i64) -> Option<Record<'a>> {
    let rows = detail.list("Difficulties")?;
    rows.records().find(|row| {
        row.i64("ModeDifficulty") == Some(mode_id(mode))
            && row.i64("Grade").unwrap_or(0) == grade
    })
}

fn open(detail: &Record<'_>, difficulty: &Record<'_>, now: i64) -> bool {
    difficulty.str("EnrollId").filter(|id| !id.is_empty()).is_none_or(|id| {
        scrap::row(detail, "Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| start <= now)
    })
}

fn highest_clear(outer: &Value) -> Option<i64> {
    let medals = outer["record"]["bandGrade"].as_object().into_iter().flat_map(|bands| {
        bands.values().filter_map(Value::as_object).flat_map(|grades| {
            grades.iter().filter_map(|(id, grade)| {
                id.starts_with("ro5_ending_").then(|| grade.as_i64()).flatten()
            })
        })
    });
    let history = outer["record"]["history"].as_array().into_iter().flatten()
        .filter(|row| row["result"].as_i64() == Some(1) && row["mode"].as_str() == Some("NORMAL"))
        .filter_map(|row| row["modeGrade"].as_i64());
    medals.chain(history).filter(|grade| *grade >= 0).max()
}

fn played_normal(outer: &Value) -> bool {
    outer["buff"]["score"].as_i64().unwrap_or(0) > 0
        || outer["record"]["history"].as_array().into_iter().flatten()
            .any(|row| row["mode"].as_str() == Some("NORMAL"))
}

fn challenges<'a>(detail: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(detail.list("Challenges"))
}

fn challenge_status(detail: &Record<'_>, outer: &Value, id: &str, challenge: &Record<'_>) -> i64 {
    let saved = outer["challenge"]["grade"][id].as_i64().unwrap_or(0);
    if saved > 0 {
        return saved;
    }
    let group = challenge.i64("ChallengeGroup").unwrap_or(1);
    i64::from(group <= 1 || challenges(detail).any(|(prior_id, prior)| {
        prior.i64("ChallengeGroup") == Some(group - 1)
            && outer["challenge"]["grade"][prior_id].as_i64() == Some(2)
    }))
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    if current_theme(state).is_some() {
        return Err(RuleError::bad_request("请先结算当前集成战略对局"));
    }
    if pkg.record(RLV2_TABLE, "Topics", THEME)
        .and_then(|row| row.i64("StartTime")).is_some_and(|start| now < start)
    {
        return Err(RuleError::bad_request("界园主题尚未开放"));
    }
    let row = difficulty(detail, mode, args.mode_grade)
        .filter(|row| open(detail, row, now))
        .ok_or_else(|| RuleError::bad_request("该界园行动模式或难度尚未开放"))?;
    if authored_reopen_cooldown_active(state, pkg, THEME, mode, now) {
        return Err(RuleError::bad_request("岁的界园志异仍在打扫园林冷却中"));
    }
    let outer = state.get(OUTER).unwrap_or(Value::Null);
    let grade = row.i64("Grade").unwrap_or(0);
    let predefined = args.predefined_id.as_deref().unwrap_or_default();
    let saved = |mode: &str, grade: i64| {
        outer["collect"]["modeGrade"][mode][grade.to_string()]["state"].as_i64().unwrap_or(0)
    };
    match mode {
        "NORMAL" if predefined.is_empty() => {
            if grade > 0 && saved(mode, grade) == 0
                && highest_clear(&outer).is_none_or(|clear| grade > clear.saturating_add(1))
            {
                return Err(RuleError::bad_request("请先通关上一级请君入园难度"));
            }
        }
        "MONTH_TEAM" if grade == 0 => {
            if !played_normal(&outer) && saved(mode, grade) == 0 {
                return Err(RuleError::bad_request("请先进行一次常规行动"));
            }
            let char_id = monthly::monthly_character(pkg, detail, THEME, predefined, now)
                .ok_or_else(|| RuleError::bad_request("该界园游客尚未开放"))?;
            return super::super::blackstream_opening::practitioner_character(pkg, char_id).map(Some);
        }
        "CHALLENGE" if grade == 0 => {
            if highest_clear(&outer).is_none() && saved(mode, grade) == 0
                && !super::super::jiyuan_mechanics::ended(state, "any")
            {
                return Err(RuleError::bad_request("请先在常规行动完成一次结局"));
            }
            let challenge = scrap::row(detail, "Challenges", predefined)
                .ok_or_else(|| RuleError::bad_request("未知界园探索条目"))?;
            if challenge_status(detail, &outer, predefined, &challenge) == 0 {
                return Err(RuleError::bad_request("请先完成上一类的一个探索条目"));
            }
        }
        _ => return Err(RuleError::bad_request("未知界园行动模式")),
    }
    Ok(None)
}

pub(in crate::rlv2) fn opening_relics(mode: &str, id: &str) -> &'static [&'static str] {
    match (mode, id) {
        ("MONTH_TEAM", "month_team_1") => &["rogue_5_relic_fight_15"],
        ("MONTH_TEAM", "month_team_2") => &["rogue_5_relic_blockg_2"],
        ("MONTH_TEAM", "month_team_3") => &["rogue_5_relic_legacy_18"],
        ("MONTH_TEAM", "month_team_4") => &["rogue_5_relic_legacy_46"],
        ("MONTH_TEAM", "month_team_5") => &["rogue_5_relic_fight_2"],
        ("MONTH_TEAM", "month_team_6") => &["rogue_5_relic_legacy_80"],
        ("MONTH_TEAM", "month_team_7") => &["rogue_5_relic_fight_4"],
        ("MONTH_TEAM", "month_team_8") => &["rogue_5_relic_legacy_57"],
        ("CHALLENGE", "rogue_5_challenge_01") => &["rogue_5_relic_legacy_41"],
        ("CHALLENGE", "rogue_5_challenge_04") => &["rogue_5_relic_legacy_128"],
        ("CHALLENGE", "rogue_5_challenge_05") => &["rogue_5_relic_speg_3", "rogue_5_relic_speg_4"],
        ("CHALLENGE", "rogue_5_challenge_06") => &["rogue_5_relic_speg_2", "rogue_5_relic_speg_5", "rogue_5_relic_speg_6"],
        ("CHALLENGE", "rogue_5_challenge_09") => &["rogue_5_relic_explore_1", "rogue_5_relic_explore_3"],
        ("CHALLENGE", "rogue_5_challenge_10") => &["rogue_5_relic_speg_2"],
        _ => &[],
    }
}

pub(in crate::rlv2) fn opening_team(character: &Value, id: &str) -> Value {
    json!({"team":id,"chars":[{"charId":character["charId"],"tmplId":null,
        "uniEquipIdOfChar":character["currentEquip"],"type":"MONTHLY"}]})
}

pub(in crate::rlv2) fn monthly_tickets(
    theme: &str, select: &str, now: i64, pool: Option<&RunPoolConfig>,
) -> Vec<String> {
    let melee = ["pioneer", "warrior", "tank", "special"];
    let ranged = ["sniper", "caster", "support", "medic"];
    [ranged, melee].into_iter().enumerate().flat_map(|(slot, professions)| {
        let tickets: Vec<_> = professions.into_iter().map(|p| format!("{theme}_recruit_ticket_{p}")).collect();
        pick_pool_n(seed(now, theme, &format!("{select}|{slot}")), &tickets, 1, pool, PoolKind::RecruitTicket)
    }).collect()
}

pub(in crate::rlv2) fn finish_opening_event(
    state: &mut PlayerState, pkg: &Package, now: i64, mut current: Value, mut player: Value,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let event = player["pending"].as_array_mut().filter(|pending| !pending.is_empty())
        .ok_or_else(|| RuleError::bad_request("没有待确认的界园开局步骤"))?.remove(0);
    let mut pushes = Vec::new();
    if event["type"].as_str() == Some("GAME_INIT_TEAM") {
        let path = ["rlv2", "run", "mappedCharacter"];
        let character = crate::ext::ext_get(&mut candidate, &path)
            .ok_or_else(|| RuleError::bad_request("没有待加入的界园游客"))?;
        current["troop"]["chars"]["1"] = character;
        crate::ext::ext_remove(&mut candidate, &path)?;
        candidate.set_value(&["rlv2", "current", "troop"], current["troop"].take())?;
    } else {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("界园主题内容缺失"))?;
        for id in event["content"]["initModeRelic"]["items"].as_array().into_iter().flatten() {
            pushes.extend(super::super::battle_reward::grant_reward_item(
                &mut candidate, pkg, THEME, &detail, &mut player, &mut current,
                &json!({"id":id,"count":1}), now,
            )?);
        }
        for part in ["inventory", "module", "buff"] {
            candidate.set_value(&["rlv2", "current", part], current[part].take())?;
        }
    }
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    *state = candidate;
    Ok(pushes)
}

pub(in crate::rlv2) fn record_month_floor(
    state: &mut PlayerState, pkg: &Package, current: &Value, floor: i64,
) -> Result<(), RuleError> {
    if current["game"]["mode"].as_str() != Some("MONTH_TEAM") {
        return Ok(());
    }
    let id = current["game"]["predefined"].as_str().unwrap_or_default();
    let Some(chat) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .and_then(|detail| scrap::row(&detail, "MonthSquad", id))
        .and_then(|row| row.str("ChatId"))
    else { return Ok(()) };
    let segments = [1, 3, 5].into_iter().filter(|&threshold| floor >= threshold).count() as i64;
    let path = ["rlv2", "outer", THEME, "collect", "chat", chat];
    if state.get_i64(&path).unwrap_or(0) < segments {
        state.set_value(&path, json!(segments))?;
    }
    Ok(())
}

fn challenge_tasks<'a>(challenge: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(challenge.list("ChallengeTasks"))
}

pub(in crate::rlv2) fn challenge_missions(state: &mut PlayerState, pkg: &Package) -> Option<Value> {
    let game = state.get(&["rlv2", "current", "game"])?;
    if game["theme"].as_str() != Some(THEME) || game["mode"].as_str() != Some("CHALLENGE") {
        return None;
    }
    let id = game["predefined"].as_str()?;
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
    let challenge = scrap::row(&detail, "Challenges", id)?;
    let missions: Vec<_> = challenge_tasks(&challenge).filter_map(|(id, task)| {
        let [value, target] = progress(state, &task)?;
        Some(json!({"tmpl":task.str("CompletionClass")?, "id":id, "progress":[value.min(target), target]}))
    }).collect();
    Some(Value::Array(missions))
}

pub(crate) fn update_challenge(state: &mut PlayerState, pkg: &Package) -> Result<(), RuleError> {
    let Some(missions) = challenge_missions(state, pkg) else {
        return Ok(());
    };
    let path = ["rlv2", "current", "player", "innerMission"];
    if state.get(&path).as_ref() != Some(&missions) {
        state.set_value(&path, missions)?;
    }
    Ok(())
}

fn progress(state: &mut PlayerState, task: &Record<'_>) -> Option<[i64; 2]> {
    let params = task.list("CompletionParams")?;
    let target = params.str(0)?.parse::<i64>().ok()?;
    let param = params.str(1).unwrap_or_default();
    let read = |state: &mut PlayerState, path: &[&str]| {
        crate::ext::ext_get_i64(state, &[&["rlv2", "run"][..], path].concat()).unwrap_or(0)
    };
    let keyed = |state: &mut PlayerState, key| {
        param.split(',').filter(|id| !id.is_empty())
            .map(|id| read(state, &[key, id])).fold(0, i64::saturating_add)
    };
    let value = match (task.str("CompletionClass")?, param) {
        ("ITEM_GET", "GOLD") => read(state, &["goldGained"]),
        ("ITEM_COST", "GOLD") => read(state, &["goldSpent"]),
        ("ITEM_COST", "HP") => read(state, &["hpSpent"]),
        ("NODE_ENTER", _) => keyed(state, "visitedNodeTypes"),
        ("CERTAIN_ENEMY_KILL", _) => keyed(state, "enemyKills"),
        ("CERTAIN_ZONE_ENTER", _) => keyed(state, "enteredZones"),
        ("SPZONE_NODE_UNLOCK", _) => read(state, &["skyUnlockedNodes"]),
        ("ENEMY_ESCAPE", _) => read(state, &["enemyEscapes"]),
        _ => return None,
    };
    Some([value, target])
}

pub(crate) fn settle_challenge(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outer: &mut Value,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    let id = current["game"]["predefined"].as_str().unwrap_or_default();
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(None);
    };
    let Some(challenge) = scrap::row(&detail, "Challenges", id) else {
        return Ok(None);
    };
    let tasks: Vec<_> = challenge_tasks(&challenge)
        .filter_map(|(id, task)| Some((id, progress(state, &task)?)))
        .collect();
    let before = outer["challenge"]["reward"][id].as_i64() == Some(1)
        || outer["challenge"]["grade"][id].as_i64() == Some(2);
    let complete = !tasks.is_empty() && tasks.iter().all(|(_, [value, target])| value >= target);
    let mut items = Vec::new();
    if complete && !before {
        let rewards = challenge.list("Rewards")
            .map(|list| RewardBundle::from_list(pkg, list)).unwrap_or_default();
        grant_rewards_with_chars(state, pkg, now, &rewards)?;
        items.extend(rewards.into_iter().map(|reward| {
            json!({"id":reward.id,"count":reward.count,"type":reward.item_type})
        }));
        outer["challenge"]["reward"][id] = json!(1);
        outer["challenge"]["grade"][id] = json!(2);
    }
    for (other, row) in challenges(&detail) {
        let status = challenge_status(&detail, outer, other, &row);
        outer["challenge"]["grade"][other] = json!(status);
    }
    let tasks: Vec<_> = tasks.into_iter().map(|(id, [value, target])| {
        json!({"taskId":id, "progress":[value.min(target), target]})
    }).collect();
    Ok(Some(json!({"items":items, "before":before, "complete":complete || before,
        "tasks":tasks, "score":0, "isHighScore":false})))
}

pub(crate) fn settle_normal(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    brief: &Value,
    success: bool,
    now: i64,
) {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else { return };
    if let Some(Value::Object(stages)) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        for (stage, count) in stages {
            let slot = &mut outer["record"]["stageCnt"][stage];
            *slot = json!(slot.as_i64().unwrap_or(0).saturating_add(count.as_i64().unwrap_or(0)));
        }
    }
    let band = brief["band"].as_str().unwrap_or_default();
    let ending = brief["ending"].as_str().unwrap_or_default();
    let grade = brief["modeGrade"].as_i64().unwrap_or(0);
    if success && !ending.is_empty() && !band.is_empty() {
        let root = band_ref_rows(&detail).into_iter().find(|(id, _)| id == band)
            .map(|(_, row)| row.normal_band_id).filter(|id| !id.is_empty())
            .unwrap_or_else(|| band.to_owned());
        let slot = &mut outer["record"]["bandCnt"][&root][ending];
        *slot = json!(slot.as_i64().unwrap_or(0).saturating_add(1));
        let slot = &mut outer["record"]["bandGrade"][&root][ending];
        *slot = json!(slot.as_i64().unwrap_or(grade).max(grade));
    }
    let constants = detail.table("DetailConst");
    let limit = constants.as_ref().and_then(|row| row.i64("HistoricalRecordsCount"))
        .and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
    let start = constants.and_then(|row| row.i64("HistoricalRecordsStartTime"));
    if let Some(limit) = limit.filter(|_| start.is_some_and(|start| now >= start)) {
        let history = &mut outer["record"]["history"];
        if !history.is_array() {
            *history = json!([]);
        }
        let history = history.as_array_mut().expect("history array");
        history.push(json!({"seed":brief["seed"], "bandId":band, "mode":"NORMAL", "modeGrade":grade,
            "ending":ending, "failEnding":brief["failEnding"], "result":i64::from(success), "endTs":brief["endTs"]}));
        let excess = history.len().saturating_sub(limit);
        history.drain(..excess);
    }
    for kind in ["copper", "relic"] {
        if let Some(Value::Object(entries)) =
            crate::ext::ext_get(state, &["rlv2", "run", "archive", kind])
        {
            for (id, attained) in entries {
                if attained.as_i64().is_some_and(|count| count > 0) {
                    outer["collect"][kind][id] = json!({"state":2,"progress":null});
                }
            }
        }
    }
    if success {
        let unlocked = outer.pointer("/buff/unlocked");
        let bonus = [("rogue_5_outbuff_21", 5), ("rogue_5_outbuff_51", 15)].into_iter()
            .filter(|(id, _)| buff_unlocked(unlocked, id)).map(|(_, amount)| amount).sum::<i64>();
        if bonus > 0 {
            let cap = detail.table("GameConst").and_then(|rows| rows.i64("BankMaxGold")).unwrap_or(999);
            let current = outer["bank"]["current"].as_i64().unwrap_or(0);
            let after = current.saturating_add(bonus).min(cap).max(current);
            outer["bank"]["current"] = json!(after);
            let record = outer["bank"]["record"].as_i64().unwrap_or(0);
            outer["bank"]["record"] = json!(record.max(after));
        }
    }
    sync_modes(outer, &detail, now);
}

pub(crate) fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else { return Ok(()) };
    let Some(mut outer) = state.get(OUTER).filter(Value::is_object) else { return Ok(()) };
    if !played_normal(&outer) {
        return Ok(());
    }
    let before = outer.clone();
    sync_modes(&mut outer, &detail, now);
    if outer != before {
        state.set_value(OUTER, outer)?;
    }
    if current_theme(state).as_deref() != Some(THEME) {
        monthly::initialise_theme_missions(state, pkg, THEME, now)?;
    }
    Ok(())
}

fn sync_modes(outer: &mut Value, detail: &Record<'_>, now: i64) {
    let cleared = highest_clear(outer);
    if let Some(difficulties) = detail.list("Difficulties") {
        for row in difficulties.records().filter(|row| open(detail, row, now)) {
            let grade = row.i64("Grade").unwrap_or(0);
            match row.i64("ModeDifficulty") {
                Some(2) => {
                    let slot = &mut outer["collect"]["modeGrade"]["NORMAL"][grade.to_string()]["state"];
                    let status = if cleared.is_some_and(|clear| grade <= clear) { 2 }
                        else { i64::from(grade == 0 || cleared.is_some_and(|clear| grade <= clear.saturating_add(1))) };
                    *slot = json!(slot.as_i64().unwrap_or(0).max(status));
                }
                Some(5) => outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"]["state"] = json!(1),
                Some(6) if cleared.is_some() => {
                    outer["collect"]["modeGrade"]["CHALLENGE"]["0"]["state"] = json!(1);
                    for (id, challenge) in challenges(detail) {
                        let status = challenge_status(detail, outer, id, &challenge);
                        outer["challenge"]["grade"][id] = json!(status);
                    }
                }
                _ => {}
            }
        }
    }
}
