use super::{ENDED, RuleError, Run, Value, inc, json, number};

const STABLE_STATS: &[(&str, &str)] = &[
    ("StableCompleteBattle", "complete_battle"),
    ("StableCostHP", "cost_hp"),
    ("StableRecruitChar", "recruit_char"),
    ("StableIntoNodeNoBattle", "into_node_nobattle"),
    ("StableShopCostGold", "shop_cost_gold"),
    ("StableUpgradeChar", "upgrade_char"),
    ("StableEnemyKillCount", "enemy_kill"),
    ("StableGainResource", "gain_resource"),
    ("StableSceneCount", "scene_count"),
    ("StableChoiceCount", "choice_count"),
];

fn played_mode<'r, 'a>(run: &'r Run<'a>) -> Result<(&'r str, &'a Value), RuleError> {
    let id = run.current["status"]["mode"]
        .as_str()
        .filter(|id| run.content["modes"][*id].is_object())
        .ok_or_else(|| RuleError::internal("灰蕈迷境结算缺少有效难度"))?;
    Ok((id, &run.content["modes"][id]))
}

pub(super) fn end(run: &mut Run<'_>, ending: Option<&str>) -> Result<(), RuleError> {
    let (_, mode) = played_mode(run)?;
    let score = score(run, mode)?;
    run.set_phase(ENDED);
    let status = &mut run.current["status"];
    status["endTime"] = json!(run.now);
    if let Some(ending) = ending {
        status["ending"] = json!(ending);
    }
    let seconds = run.now.saturating_sub(number(&status["startTime"]));
    let record = &mut run.current["record"];
    record["ending"] = json!(ending.unwrap_or_default());
    record["isDead"] = json!(ending.is_none());
    record["totalSeconds"] = json!(seconds.clamp(0, i64::from(i32::MAX)));
    record["totalScore"] = json!(score);
    refresh_unlocks(run, mode)?;
    Ok(())
}

pub(super) fn settle(run: &mut Run<'_>) -> Result<(), RuleError> {
    let (mode_id, mode) = played_mode(run)?;
    let mode_id = mode_id.to_owned();
    let end_time = number(&run.current["status"]["endTime"]);
    run.stable["stats"] = refresh_unlocks(run, mode)?;

    let record = &run.current["record"];
    for (field, section, timestamp) in [
        ("unlockRelic", "relic", end_time),
        ("unlockMode", "mode", end_time.clamp(0, i64::from(i32::MAX))),
    ] {
        for id in record[field].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let entry = &mut run.stable[section][id];
            entry["uts"] = json!(timestamp);
            entry["cnt"] = json!(number(&entry["cnt"]));
        }
    }
    if let Some(ending) = cleared_ending(run).map(str::to_owned) {
        let ending = &mut run.stable["ending"][ending];
        inc(&mut ending["cnt"], 1);
        if let Some(initial) = record["initialRelic"].as_str().filter(|id| !id.is_empty()) {
            inc(&mut ending["initialRelic"][initial], 1);
        }
        let played = &mut run.stable["mode"][mode_id];
        played["uts"] = json!(number(&played["uts"]));
        inc(&mut played["cnt"], 1);
    }
    Ok(())
}

fn score(run: &Run<'_>, mode: &Value) -> Result<i64, RuleError> {
    let record = &run.current["record"];
    let constants = &run.content["constTable"];
    let passed_zone = number(&record["passedZone"]).max(0) as usize;
    let mut total = constants["clearZoneScores"][passed_zone]
        .as_i64()
        .ok_or_else(|| RuleError::internal("灰蕈迷境缺少楼层得分"))?;
    for (count, points) in [
        ("moveTimes", "moveToNodeScore"),
        ("battleNormalTimes", "clearNormalBattleScore"),
        ("battleEliteTimes", "clearEliteBattleScore"),
        ("battleBossTimes", "clearBossBattleScore"),
        ("holdRelicCount", "gainRelicScore"),
        ("recruitChars", "gainCharacterScore"),
    ] {
        let points = constants[points]
            .as_i64()
            .ok_or_else(|| RuleError::internal(format!("灰蕈迷境缺少计分项 {points}")))?;
        total = total.saturating_add(number(&record[count]).saturating_mul(points));
    }
    let factor = mode["scoreFactor"]
        .as_f64()
        .ok_or_else(|| RuleError::internal("灰蕈迷境难度缺少得分倍率"))?;
    Ok(((total as f64 * factor).round() as i64).clamp(0, i64::from(i32::MAX)))
}

fn merge_stats(stats: &mut Value, counters: &Value) {
    for &(_, field) in STABLE_STATS {
        let value = &counters[field];
        if let Some(counts) = value.as_object() {
            for (id, count) in counts {
                inc(&mut stats[field][id], number(count));
            }
        } else if number(value) > 0 {
            inc(&mut stats[field], number(value));
        }
    }
}

fn cleared_ending<'a>(run: &'a Run<'_>) -> Option<&'a str> {
    run.current["record"]["ending"]
        .as_str()
        .filter(|ending| run.content["endings"][*ending].is_object())
}

fn refresh_unlocks(run: &mut Run<'_>, mode: &Value) -> Result<Value, RuleError> {
    let allowed = mode["canUnlockItem"]
        .as_i64()
        .ok_or_else(|| RuleError::internal("灰蕈迷境难度缺少解锁规则"))? > 0;
    let mut stats = run.stable["stats"]
        .as_object()
        .map_or_else(|| json!({}), |_| run.stable["stats"].clone());
    if allowed {
        merge_stats(&mut stats, &run.meta.counters);
    }
    let mut relics = Vec::new();
    let mut modes = Vec::new();
    if allowed && !run.meta.full_unlock {
        for (id, item) in run.content["itemTable"]["items"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if item["type"] == "RELIC"
                && number(&run.stable["relic"][id]["uts"]) <= 0
                && unlocks_relic(run, &stats, item)
            {
                relics.push(id.as_str());
            }
        }
        if cleared_ending(run).is_some() {
            let played_mode = &run.current["status"]["mode"];
            for (id, mode) in run.content["modes"].as_object().into_iter().flatten() {
                if mode["unlockMode"] == *played_mode && number(&run.stable["mode"][id]["uts"]) <= 0
                {
                    modes.push(id.as_str());
                }
            }
        }
    }
    run.current["record"]["unlockRelic"] = json!(relics);
    run.current["record"]["unlockMode"] = json!(modes);
    Ok(stats)
}

fn unlocks_relic(run: &Run<'_>, stats: &Value, item: &Value) -> bool {
    let Some(condition) = item["unlockCond"].as_str() else {
        return false;
    };
    if let Some(&(_, stable_field)) = STABLE_STATS.iter().find(|(name, _)| *name == condition) {
        let stable_unlock = &item["stableUnlockCond"];
        let count = match stable_unlock["unlockCondDetail"].as_str() {
            Some("") => &stats[stable_field],
            Some(detail) => &stats[stable_field][detail],
            None => return false,
        };
        let required = number(&stable_unlock["unlockCnt"]);
        return required > 0 && number(count) >= required;
    }

    let params: Vec<_> = item["unlockCondParams"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|param| param.as_str().unwrap_or_default())
        .collect();
    let counters = &run.meta.counters;
    let status = &run.current["status"];
    let initial = &run.current["record"]["initialRelic"];
    let ending = cleared_ending(run);
    let minimum = |count: i64, limit: &str| limit.parse::<i64>().is_ok_and(|limit| count >= limit);
    match (condition, params.as_slice()) {
        ("ZoneEndHPBigger", [zone, limit]) => limit
            .parse::<i64>()
            .is_ok_and(|limit| number(&counters["floor_hp"][*zone]) > limit),
        ("ZoneEndGoldEqual", [zone, limit]) => counters["floor_gold"][*zone]
            .as_i64()
            .is_some_and(|gold| limit.parse::<i64>() == Ok(gold)),
        ("SceneChooseCount", [choice, limit]) => {
            minimum(number(&counters["scene_choice_max"][*choice]), limit)
        }
        ("HaveResource", ["squad_capacity", limit]) => {
            minimum(number(&status["squadCapacity"]), limit)
        }
        ("HaveCharRarity", [rarity, limit]) => {
            minimum(number(&counters["roster_rarity"][*rarity]), limit)
        }
        ("CompleteBattleCondition1", ["1", profession, limit]) => minimum(
            number(&counters["battle_profession_max"][*profession]),
            limit,
        ),
        ("CompleteBattleCondition2", ["1", stage, "0"]) => {
            number(&counters["battle_perfect"][*stage]) > 0
        }
        ("CompleteGame", ["1"]) => ending.is_some(),
        ("CompleteGameCondition1", ["1", limit]) => {
            ending.is_some() && minimum(number(&status["hp"]), limit)
        }
        ("CompleteGameCondition2", ["1", jobs, limit]) => {
            let count = jobs
                .split(',')
                .map(|id| number(&counters["roster_profession"][id]))
                .sum();
            ending.is_some() && minimum(count, limit)
        }
        ("CompleteGameCondition3", ["1", limit]) => {
            let hope =
                number(&status["populationMax"]).saturating_sub(number(&status["populationCost"]));
            ending.is_some() && minimum(hope, limit)
        }
        ("CompleteGameCondition4", ["1", limit]) => {
            ending.is_some() && minimum(number(&status["populationMax"]), limit)
        }
        ("CompleteGameCondition5", ["1", limit]) => {
            ending.is_some() && minimum(number(&status["gold"]), limit)
        }
        ("CompleteGameCondition6", ["1", limit]) => {
            ending.is_some()
                && minimum(
                    run.current["chars"]
                        .as_object()
                        .map_or(0, |chars| chars.len() as i64),
                    limit,
                )
        }
        ("CompleteGameCondition7", ["1", team]) => ending.is_some() && initial == *team,
        ("CompleteGameCondition8", ["1", required]) => ending == Some(*required),
        ("CompleteGameCondition9", ["1", team, required]) => {
            ending == Some(*required) && initial == *team
        }
        _ => false,
    }
}
