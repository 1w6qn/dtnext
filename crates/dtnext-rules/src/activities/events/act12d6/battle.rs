use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::character::char_profession;

use super::dungeon::{BOSS, ELITE, NORMAL};
use super::*;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ActiveBattle {
    id: String,
    stage: String,
    position: Position,
    login_time: i64,
    hp: i64,
    bonus_hp: i64,
    chest_enemy: i64,
    squad: Value,
    professions: BTreeMap<String, i64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BattleReceipt {
    id: String,
    login_time: i64,
    response: Value,
}

pub(super) fn start(
    run: &mut Run<'_>,
    package: &Package,
    to: Position,
    stage: &str,
    squad: &Value,
    battle_id: &str,
    login_time: i64,
) -> Result<Value, RuleError> {
    if let Some(active) = run.meta.battle.as_ref().filter(|active| {
        run.phase() == IN_BATTLE && active.position == to && active.stage == stage && active.squad == *squad
    }) {
        return Ok(json!({"result":0,"battleId":active.id,"chestEnemy":active.chest_enemy}));
    }
    if run.phase() == MOVE {
        dungeon::move_to(run, to)?;
    }
    run.require(BATTLE)?;
    if dungeon::position(run)? != to
        || dungeon::node(run, to)["stageId"] != stage
        || !run.content["stages"][stage].is_object()
    {
        return Err(RuleError::bad_request("作战与当前灰蕈迷境节点不匹配"));
    }
    let slots = squad["slots"]
        .as_array()
        .ok_or_else(|| RuleError::bad_request("灰蕈迷境编队缺少干员列表"))?;
    let mut selected = BTreeSet::new();
    let mut professions = BTreeMap::new();
    for slot in slots.iter().filter(|slot| !slot.is_null()) {
        let inst = slot["charInstId"]
            .as_i64()
            .ok_or_else(|| RuleError::bad_request("灰蕈迷境编队干员编号无效"))?;
        if inst <= 0 {
            continue;
        }
        let inst = inst.to_string();
        let operator = &run.current["chars"][&inst];
        if !operator.is_object() || !selected.insert(inst) {
            return Err(RuleError::bad_request("灰蕈迷境编队含未招募或重复的干员"));
        }
        let profession = operator["charId"]
            .as_str()
            .and_then(|id| char_profession(package, id))
            .ok_or_else(|| RuleError::internal("灰蕈迷境编队干员缺少职业数据"))?;
        *professions.entry(profession).or_insert(0) += 1;
    }
    if selected.is_empty()
        || selected.len() as i64 > number(&run.current["status"]["squadCapacity"])
    {
        return Err(RuleError::bad_request("灰蕈迷境编队不符合携带上限"));
    }
    let hp = number(&run.current["status"]["hp"]);
    let bonus_hp = dungeon::relic_buffs(run)
        .filter(|buff| buff["key"] == "level_life_point_add")
        .map(|buff| dungeon::amount(dungeon::blackboard(buff, "value")))
        .fold(0_i64, i64::saturating_add);
    let chest_enemy = if stage.starts_with("ro_t_") || stage.starts_with("ro_ev_") {
        0
    } else {
        match run.sample(12) {
            0 => 1,
            1 => 2,
            _ => 0,
        }
    };
    run.meta.battle = Some(ActiveBattle {
        id: battle_id.to_owned(),
        stage: stage.to_owned(),
        position: to,
        login_time,
        hp,
        bonus_hp,
        chest_enemy,
        squad: squad.clone(),
        professions,
    });
    recruit::clear_active(run);
    run.set_phase(IN_BATTLE);
    Ok(json!({"result":0,"battleId":battle_id,"chestEnemy":chest_enemy}))
}

pub(super) fn abort(run: &mut Run<'_>) -> Result<(), RuleError> {
    run.meta.battle = None;
    records::end(run, None)
}

pub(super) fn end(
    run: &mut Run<'_>,
    data: &str,
    battle_data: &Value,
    _battle_log: Option<&str>,
) -> Result<Value, RuleError> {
    if !battle_data.is_object() || data.is_empty() || data.len() > 1_048_576 {
        return Err(RuleError::bad_request("灰蕈迷境战报无效"));
    }
    if let Some(receipt) = &run.meta.last_battle {
        if dtnext_rules_core::report::decrypt_battle_data(data, receipt.login_time)
            .is_ok_and(|report| report["battleId"] == receipt.id)
        {
            return Ok(receipt.response.clone());
        }
    }
    run.require(IN_BATTLE)?;
    let active = run
        .meta
        .battle
        .take()
        .ok_or_else(|| RuleError::bad_request("缺少灰蕈迷境作战凭证"))?;
    let report = dtnext_rules_core::report::decrypt_battle_data(data, active.login_time)
        .map_err(|_| RuleError::bad_request("灰蕈迷境战报解码失败"))?;
    if report["battleId"] != active.id {
        return Err(RuleError::bad_request("战报与当前灰蕈迷境作战不匹配"));
    }
    let outcome = report["completeState"]
        .as_i64()
        .filter(|&value| (0..=3).contains(&value))
        .ok_or_else(|| RuleError::bad_request("灰蕈迷境战报缺少作战结果"))?;
    let stats = &report["battleData"]["stats"];
    let won = outcome >= 2 && report["giveUp"] != true && report["interrupt"] != true;
    let left =
        stats["leftHp"]
            .as_i64()
            .unwrap_or(if won { active.hp + active.bonus_hp } else { 0 });
    let remaining = left.clamp(0, active.hp);
    let lost = active.hp - remaining;
    run.current["status"]["hp"] = json!(remaining);
    inc(&mut run.meta.counters["cost_hp"], lost);
    let mut chest_killed = false;
    for enemy in stats["enemyStats"].as_array().into_iter().flatten() {
        let key = &enemy["Key"];
        if key["isInvalidKilled"] == true || (key["counterType"] != 0 && key["counterType"] != "KILL") {
            continue;
        }
        let Some(id) = key["enemyId"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let count = number(&enemy["Value"]);
        if count > 0 {
            inc(&mut run.meta.counters["enemy_kill"][id], count);
            chest_killed |= run.content["constTable"]["mimicEnemyIds"]
                .as_array()
                .is_some_and(|ids| ids.contains(&key["enemyId"]));
        }
    }
    if !won || remaining == 0 {
        records::end(run, None)?;
    } else {
        let stage_info = &run.content["stages"][&active.stage];
        let (kind, counter) = if number(&stage_info["isBoss"]) > 0 {
            (BOSS, "battleBossTimes")
        } else if number(&stage_info["isElite"]) > 0 {
            (ELITE, "battleEliteTimes")
        } else {
            (NORMAL, "battleNormalTimes")
        };
        inc(&mut run.current["record"][counter], 1);
        inc(&mut run.meta.counters["complete_battle"], 1);
        inc(&mut run.meta.counters["battle_clear"][kind], 1);
        inc(&mut run.stable["stages"][&active.stage]["count"], 1);
        for (profession, count) in active.professions {
            let record = &mut run.meta.counters["battle_profession_max"][profession];
            *record = json!(number(record).max(count));
        }
        if outcome == 3 && lost == 0 {
            inc(&mut run.current["status"]["perfectWinStreak"], 1);
            inc(&mut run.meta.counters["battle_perfect"][&active.stage], 1);
        } else {
            run.current["status"]["perfectWinStreak"] = json!(0);
        }
        let earn = earn_experience(run, &active.stage, kind);
        let rewards = dungeon::battle_rewards(run, kind, chest_killed);
        let node = dungeon::node_mut(run, active.position);
        node["earn"] = earn;
        node["battleReward"] = Value::Array(rewards);
        run.set_phase(REWARD);
    }
    let response = json!({"result":0,"apFailReturn":0,"rewards":[],"unusualRewards":[],"additionalRewards":[],
        "diamondMaterialRewards":[],"furnitureRewards":[]});
    run.meta.last_battle = Some(BattleReceipt {
        id: active.id,
        login_time: active.login_time,
        response: response.clone(),
    });
    Ok(response)
}

fn earn_experience(run: &mut Run<'_>, stage: &str, kind: &str) -> Value {
    let floor = dungeon::zone(run).clamp(0, 5) as usize;
    let xp = match stage {
        "ro_t_1" => 3,
        "ro_t_2" => 5,
        "ro_t_3" => 7,
        "ro_ev_1" => 40,
        "ro_ev_2" => 24,
        _ => match kind {
            ELITE => [12, 18, 24, 30, 38, 38][floor],
            BOSS => [0, 0, 32, 0, 50, 50][floor],
            _ => [10, 12, 16, 20, 25, 25][floor],
        },
    };
    let xp = dungeon::battle_earn(run, "exp", xp);
    let old_capacity = number(&run.current["status"]["squadCapacity"]);
    let old_population = number(&run.current["status"]["populationMax"]);
    inc(&mut run.current["status"]["exp"], xp);
    let mut level = number(&run.current["status"]["level"]);
    loop {
        let next = &run.content["constTable"]["playerLevelTable"][(level + 1).to_string()];
        let threshold = number(&next["exp"]);
        if threshold <= 0 || number(&run.current["status"]["exp"]) < threshold {
            break;
        }
        level += 1;
        inc(&mut run.current["status"]["exp"], -threshold);
        inc(
            &mut run.current["status"]["populationMax"],
            number(&next["populationUp"]),
        );
        let cap = number(&run.content["constTable"]["squadCapacityMax"]);
        let capacity = &mut run.current["status"]["squadCapacity"];
        *capacity = json!((number(capacity) + number(&next["squadCapacityUp"])).min(cap));
    }
    run.current["status"]["level"] = json!(level);
    let population = number(&run.current["status"]["populationMax"]) - old_population;
    if population > 0 {
        inc(&mut run.meta.counters["gain_resource"]["population"], population);
    }
    json!({"exp":xp,"populationMax":population,
        "squadCapacity":number(&run.current["status"]["squadCapacity"]) - old_capacity,"hp":0})
}
