use super::{ENDED, RuleError, Run, Value, inc, json, number};

const STAT_COUNTS: &[&str] = &[
    "complete_battle",
    "cost_hp",
    "recruit_char",
    "into_node_nobattle",
    "shop_cost_gold",
    "upgrade_char",
];
const STAT_MAPS: &[&str] = &["enemy_kill", "gain_resource", "scene_count", "choice_count"];

pub(super) fn end(run: &mut Run<'_>, ending: Option<&str>) {
    run.set_phase(ENDED);
    let status = &mut run.current["status"];
    status["endTime"] = json!(run.now);
    if let Some(ending) = ending {
        status["ending"] = json!(ending);
    }
    let seconds = run.now.saturating_sub(number(&status["startTime"]));
    let score = score(run);
    let record = &mut run.current["record"];
    record["ending"] = json!(ending.unwrap_or_default());
    record["isDead"] = json!(ending.is_none());
    record["totalSeconds"] = json!(seconds.clamp(0, i64::from(i32::MAX)));
    record["totalScore"] = json!(score);
    let stats = merged_stats(run);
    refresh_unlocks(run, &stats);
}

pub(super) fn settle(run: &mut Run<'_>) -> Result<(), RuleError> {
    let status = &run.current["status"];
    let mode = status["mode"]
        .as_str()
        .filter(|mode| run.content["modes"][*mode].is_object())
        .ok_or_else(|| RuleError::internal("灰蕈迷境结算缺少有效难度"))?
        .to_owned();
    let end_time = number(&status["endTime"]);
    let stats = merged_stats(run);
    refresh_unlocks(run, &stats);
    run.stable["stats"] = stats;

    let record = &run.current["record"];
    for id in record["unlockRelic"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let relic = &mut run.stable["relic"][id];
        relic["uts"] = json!(end_time);
        relic["cnt"] = json!(number(&relic["cnt"]));
    }
    for id in record["unlockMode"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let mode = &mut run.stable["mode"][id];
        mode["uts"] = json!(end_time.clamp(0, i64::from(i32::MAX)));
        mode["cnt"] = json!(number(&mode["cnt"]));
    }
    if let Some(ending) = cleared_ending(run).map(str::to_owned) {
        let ending = &mut run.stable["ending"][ending];
        inc(&mut ending["cnt"], 1);
        if let Some(initial) = record["initialRelic"].as_str().filter(|id| !id.is_empty()) {
            inc(&mut ending["initialRelic"][initial], 1);
        }
        let played = &mut run.stable["mode"][mode];
        played["uts"] = json!(number(&played["uts"]));
        inc(&mut played["cnt"], 1);
    }
    Ok(())
}

fn score(run: &Run<'_>) -> i64 {
    let record = &run.current["record"];
    let constants = &run.content["constTable"];
    let passed_zone = number(&record["passedZone"]).max(0) as usize;
    let floors = &constants["clearZoneScores"];
    let mut total = number(&floors[passed_zone]);
    for (count, points) in [
        ("moveTimes", "moveToNodeScore"),
        ("battleNormalTimes", "clearNormalBattleScore"),
        ("battleEliteTimes", "clearEliteBattleScore"),
        ("battleBossTimes", "clearBossBattleScore"),
        ("holdRelicCount", "gainRelicScore"),
        ("recruitChars", "gainCharacterScore"),
    ] {
        total =
            total.saturating_add(number(&record[count]).saturating_mul(number(&constants[points])));
    }
    let mode = run.current["status"]["mode"].as_str().unwrap_or_default();
    let factor = run.content["modes"][mode]["scoreFactor"]
        .as_f64()
        .unwrap_or(1.0);
    ((total as f64 * factor).round() as i64).clamp(0, i64::from(i32::MAX))
}

fn mode_allows_relic_unlocks(run: &Run<'_>) -> bool {
    let mode = run.current["status"]["mode"].as_str().unwrap_or_default();
    number(&run.content["modes"][mode]["canUnlockItem"]) > 0
}

fn merged_stats(run: &Run<'_>) -> Value {
    let mut stats = run.stable["stats"]
        .as_object()
        .map_or_else(|| json!({}), |_| run.stable["stats"].clone());
    if !mode_allows_relic_unlocks(run) {
        return stats;
    }
    for &field in STAT_COUNTS {
        let count = number(&run.meta.counters[field]);
        if count > 0 {
            inc(&mut stats[field], count);
        }
    }
    for &field in STAT_MAPS {
        for (id, count) in run.meta.counters[field].as_object().into_iter().flatten() {
            inc(&mut stats[field][id], number(count));
        }
    }
    stats
}

fn cleared_ending<'a>(run: &'a Run<'_>) -> Option<&'a str> {
    run.current["record"]["ending"]
        .as_str()
        .filter(|ending| run.content["endings"][*ending].is_object())
}

fn refresh_unlocks(run: &mut Run<'_>, stats: &Value) {
    let mut relics = Vec::new();
    let mut modes = Vec::new();
    if !run.meta.full_unlock && mode_allows_relic_unlocks(run) {
        for (id, item) in run.content["itemTable"]["items"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if item["type"] == "RELIC"
                && number(&run.stable["relic"][id]["uts"]) <= 0
                && unlocks_relic(run, stats, item)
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
}

fn unlocks_relic(run: &Run<'_>, stats: &Value, item: &Value) -> bool {
    let condition = item["unlockCond"].as_str().unwrap_or_default();
    let stable_field = match condition {
        "StableCompleteBattle" => "complete_battle",
        "StableCostHP" => "cost_hp",
        "StableRecruitChar" => "recruit_char",
        "StableIntoNodeNoBattle" => "into_node_nobattle",
        "StableShopCostGold" => "shop_cost_gold",
        "StableUpgradeChar" => "upgrade_char",
        "StableEnemyKillCount" => "enemy_kill",
        "StableGainResource" => "gain_resource",
        "StableSceneCount" => "scene_count",
        "StableChoiceCount" => "choice_count",
        _ => "",
    };
    if !stable_field.is_empty() {
        let stable_unlock = &item["stableUnlockCond"];
        let detail = stable_unlock["unlockCondDetail"]
            .as_str()
            .unwrap_or_default();
        let count = if detail.is_empty() {
            &stats[stable_field]
        } else {
            &stats[stable_field][detail]
        };
        return number(&stable_unlock["unlockCnt"]) > 0
            && number(count) >= number(&stable_unlock["unlockCnt"]);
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
