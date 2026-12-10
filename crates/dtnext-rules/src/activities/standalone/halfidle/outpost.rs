use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::{DungeonStageField, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    credit, encode, entries, item_list, json_error, missions, production, roster, rows, strings,
    Content, Progress, Settlement, EXT,
};
use crate::battle::{self, COMPLETE_STATE, FAIL_STATE};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::{grant_reward, RewardBundle};
use crate::battle::report::{decrypt_battle_data, login_time_of};
use crate::RuleError;

#[derive(Deserialize, Serialize)]
struct Battle {
    id: String,
    stage: String,
    started_at: i64,
    login_time: i64,
    operators: BTreeMap<String, String>,
    forms: BTreeSet<String>,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    battle: Battle,
    response: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BattleSettlement {
    character_level_dict: BTreeMap<String, i64>,
    resource_num_dict: BTreeMap<String, i64>,
    boss_state: i64,
    battle_process: i64,
}

pub(super) fn unlock_stages(
    state: &mut PlayerState,
    package: &Package,
    content: &Content<'_>,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    if !content.playing(now) {
        return Ok(Vec::new());
    }
    let mut unlocked = Vec::new();
    for id in strings(content.detail.list("StageIds")) {
        let path = ["dungeon", "stages", id];
        if state.get(&path).is_none_or(|value| value.is_null())
            && stage_open(state, package, id, now)
        {
            state.seed_dungeon_stage(id)?;
            unlocked.push(id.to_owned());
        }
    }
    if !unlocked.is_empty() {
        crate::system_push::enqueue(state, "act1halfidleUnlockStage",
            json!({"actId":super::ID,"stageList":unlocked}))?;
    }
    Ok(unlocked)
}

fn stage_open(state: &mut PlayerState, package: &Package, id: &str, now: i64) -> bool {
    package
        .record(battle::STAGE_TABLE, battle::STAGE_VALID_INFO_CONTAINER, id)
        .is_some_and(|window| {
            matches!((window.i64("StartTs"), window.i64("EndTs")),
                (Some(start), Some(end)) if (start..=end).contains(&now))
        })
        && battle::resolve_stage_at(package, id, now).is_some_and(|stage| {
            battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
        })
}

pub(super) fn start(
    state: &mut PlayerState,
    package: &Package,
    content: &Content<'_>,
    progress: &Progress,
    now: i64,
    stage: &str,
    slots: &Value,
    traps: &[String],
    battle_id: &str,
) -> Result<Value, RuleError> {
    if content.stage(stage).is_none() || !stage_open(state, package, stage, now) {
        return Err(RuleError::bad_request("前哨支点未开放"));
    }
    let tutorial = content.constants.str("TutorialStageId") == Some(stage);
    let mut operators = BTreeMap::new();
    let mut forms = BTreeSet::new();
    if tutorial {
        let predefined: BTreeSet<_> =
            strings(content.constants.list("PredefinedCharIds")).collect();
        forms.extend(predefined.iter().map(|id| (*id).to_owned()));
        operators.extend(
            progress
                .troop
                .chars
                .iter()
                .filter(|(_, operator)| predefined.contains(operator.char_id.as_str()))
                .map(|(id, operator)| (id.clone(), operator.char_id.clone())),
        );
    } else {
        let mut selected = BTreeSet::new();
        for slot in crate::quest::parse_slots(slots)?.into_iter().flatten() {
            let id = slot.char_inst_id.to_string();
            let operator = progress
                .troop
                .chars
                .get(&id)
                .filter(|operator| roster::can_deploy(state, progress, operator))
                .ok_or_else(|| RuleError::bad_request("编队包含未加入战备的干员"))?;
            if !selected.insert(operator.char_id.as_str()) {
                return Err(RuleError::bad_request("战备编队包含重复干员"));
            }
            let form = match slot.current_tmpl {
                Some(form) if form == operator.char_id => form,
                Some(form)
                    if operator.char_id == "char_002_amiya"
                        && operator.evolve_phase == 2
                        && package
                            .record("char_patch_table", "PatchChars", &form)
                            .is_some()
                        && matches!(form.as_str(), "char_1001_amiya2" | "char_1037_amiya3")
                        && crate::char_ops::template_unlocked(state, package, &form) =>
                {
                    form
                }
                Some(_) => return Err(RuleError::bad_request("战备干员升变形态不可用")),
                None => operator.char_id.clone(),
            };
            forms.insert(operator.char_id.clone());
            forms.insert(form);
            operators.insert(id, operator.char_id.clone());
        }
        if operators.is_empty() {
            return Err(RuleError::bad_request("战备编队为空"));
        }
        validate_traps(content, progress, stage, traps)?;
    }
    let battle = Battle {
        id: battle_id.to_owned(),
        stage: stage.to_owned(),
        started_at: now,
        login_time: login_time_of(state),
        operators,
        forms,
    };
    ext_set(state, &[EXT, "pendingBattle"], encode(&battle)?)?;
    let mut entry = state.dungeon_stage_entry_with_defaults(stage);
    let count = entry.get(DungeonStageField::StartTimes).unwrap_or(0);
    entry.set(DungeonStageField::StartTimes, count.saturating_add(1));
    state.put_dungeon_stage_entry(entry)?;
    Ok(json!({"battleId": battle_id}))
}

fn validate_traps(
    content: &Content<'_>,
    progress: &Progress,
    stage: &str,
    traps: &[String],
) -> Result<(), RuleError> {
    let invalid = || RuleError::bad_request("支点生产模块编队不合法");
    let max = content.constants.i64("MaxDeckCardNum").unwrap_or(0).max(0) as usize;
    let selected: BTreeSet<_> = traps.iter().map(String::as_str).collect();
    if traps.len() > max || selected.len() != traps.len() {
        return Err(invalid());
    }
    let special: BTreeSet<_> = strings(content.constants.list("UnlockSpecialPlot")).collect();
    let mut counts: BTreeMap<i64, i64> = BTreeMap::new();
    for id in selected {
        let kind = entries(content.detail.list("PlotData"))
            .find_map(|(key, plot)| (key == id).then(|| plot.i64("PlotType")).flatten())
            .filter(|_| special.contains(id) || progress.troop.trap.iter().any(|plot| plot == id))
            .ok_or_else(invalid)?;
        *counts.entry(kind).or_default() += 1;
    }
    for kind in rows(content.detail.list("PlotTypeData")).filter_map(|row| row.table("Value")) {
        let Some(limits) = rows(kind.list("PlotSquadLimit"))
            .find(|row| row.str("Key") == Some(stage))
            .and_then(|row| row.list("Value"))
        else {
            continue;
        };
        let count = counts
            .get(&kind.i64("PlotType").unwrap_or(0))
            .copied()
            .unwrap_or(0);
        let (Some(min), Some(max)) = (limits.i64(0), limits.i64(1)) else {
            return Err(RuleError::internal("支点生产模块数量配置无效"));
        };
        if !(min..=max).contains(&count) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(super) fn finish(
    state: &mut PlayerState,
    package: &Package,
    content: &Content<'_>,
    progress: &mut Progress,
    now: i64,
    data: &str,
    battle_data: &Value,
    settlement: &Value,
    gained: &mut BTreeMap<String, i64>,
) -> Result<Value, RuleError> {
    let pending = ext_get(state, &[EXT, "pendingBattle"])
        .map(serde_json::from_value::<Battle>)
        .transpose()
        .map_err(json_error)?;
    let matched = pending
        .as_ref()
        .and_then(|battle| match_report(battle, data));
    let (battle, mut report) = match (pending, matched) {
        (Some(battle), Some(report)) => (battle, report),
        _ => {
            if let Some(receipt) = ext_get(state, &[EXT, "battleReceipt"])
                .map(serde_json::from_value::<Receipt>)
                .transpose()
                .map_err(json_error)?
                .filter(|receipt| match_report(&receipt.battle, data).is_some())
            {
                return Ok(receipt.response);
            }
            return Err(RuleError::bad_request("战报与待结算支点不匹配"));
        }
    };
    if !content.playing(battle.started_at)
        || now < battle.started_at
        || !battle_data.is_object()
        || marked_cheat(battle_data)
        || marked_cheat(&report["battleData"])
    {
        return Err(RuleError::bad_request("支点建设战报无效"));
    }
    let info: BattleSettlement = serde_json::from_value(settlement.clone())
        .map_err(|_| RuleError::bad_request("支点建设结算数据格式错误"))?;
    if !(0..=100).contains(&info.battle_process)
        || !(0..=2).contains(&info.boss_state)
        || info.resource_num_dict.values().any(|&count| count < 0)
    {
        return Err(RuleError::bad_request("支点建设结算数据超出范围"));
    }
    let stage = content
        .stage(&battle.stage)
        .ok_or_else(|| RuleError::internal("缺少支点产出配置"))?;
    let aborted = ["interrupt", "giveUp"].into_iter().any(|key| {
        report[key].as_bool() == Some(true) || report[key].as_i64().is_some_and(|n| n != 0)
    });
    let (_, rank, _) = battle::report::report_fields(&report);
    let tutorial = content.constants.str("TutorialStageId") == Some(battle.stage.as_str());
    let clear =
        !aborted && (info.boss_state == 2 || tutorial && info.battle_process == 100 && rank >= 2);

    let mut rate = BTreeMap::new();
    for (id, config) in entries(stage.list("ProductionData")) {
        let amount = info.resource_num_dict.get(id).copied().unwrap_or(0);
        let drop = amount.min(config.i64("MaxDropValue").unwrap_or(0).max(0));
        if drop > 0 {
            gained.insert(id.to_owned(), drop);
        }
        let efficiency = drop.min(config.i64("EfficiencyMax").unwrap_or(0).max(0));
        if efficiency > 0 {
            rate.insert(id.to_owned(), efficiency);
        }
    }
    let points = credit(progress, content, gained)?;
    let mut levels = Vec::new();
    for (id, applied) in &info.character_level_dict {
        // 教学固定编队与活动仓库独立。只认可开战快照中实际属于本人的实例。
        let operator = progress
            .troop
            .chars
            .get_mut(id)
            .filter(|operator| battle.operators.get(id) == Some(&operator.char_id));
        if let Some(operator) = operator {
            let cap =
                roster::battle_level_cap(package, content, operator).unwrap_or(operator.level);
            let new_level = (*applied).min(cap);
            if new_level > operator.level {
                operator.level = new_level;
                levels.push(operator.inst_id);
            }
        }
    }
    let mut entry = state.dungeon_stage_entry_with_defaults(&battle.stage);
    let best_state = entry.get(DungeonStageField::State).unwrap_or(0);
    let mut first_rewards = Vec::new();
    if clear {
        let count = entry.get(DungeonStageField::CompleteTimes).unwrap_or(0);
        entry.set(DungeonStageField::CompleteTimes, count.saturating_add(1));
        if best_state < 2 {
            let diamond = package
                .record(battle::STAGE_TABLE, battle::STAGES_CONTAINER, &battle.stage)
                .and_then(|stage| stage.i64("DiamondOnceDrop"))
                .unwrap_or(0);
            if diamond > 0
                && grant_reward(
                    state,
                    Some(package),
                    now,
                    &RewardBundle::new("4002", diamond, "DIAMOND"),
                )?
            {
                first_rewards.push(json!({"id": "4002", "type": "DIAMOND", "count": diamond}));
            }
        }
    }
    entry.set(DungeonStageField::State, best_state.max(if clear { COMPLETE_STATE } else { FAIL_STATE }));
    state.put_dungeon_stage_entry(entry)?;
    let boss_state = if aborted && info.boss_state == 2 {
        1
    } else {
        info.boss_state
    };
    let stage = progress.stage.entry(battle.stage.clone()).or_default();
    stage.boss_state = stage
        .boss_state
        .max(boss_state)
        .max(if clear { 2 } else { 0 });
    if strings(content.constants.list("NormalStageIds")).any(|id| id == battle.stage) {
        if stage.rate.is_none() {
            stage.rate = Some(rate.clone());
        }
        progress.settle_info = Some(Settlement {
            rate,
            boss_state,
            stage_id: battle.stage.clone(),
            progress: info.battle_process,
        });
        production::sync_rate(content, progress);
    }
    battle::report::merge_activity_battle_stats(&mut report, Some(battle_data));
    let (skills, damage) = actions(package, &battle, &report["battleData"]["stats"]);
    missions::battle_event(
        state,
        &battle.stage,
        info.battle_process,
        boss_state,
        &skills,
        &damage,
    )?;
    let unlocked = unlock_stages(state, package, content, now)?;
    let response = json!({
        "firstRewards": first_rewards, "unlockStages": unlocked, "charLvUp": levels,
        "bossState": boss_state, "progress": info.battle_process,
        "milestoneAdd": points, "items": item_list(gained),
    });
    ext_set(
        state,
        &[EXT, "battleReceipt"],
        encode(&Receipt {
            battle,
            response: response.clone(),
        })?,
    )?;
    ext_remove(state, &[EXT, "pendingBattle"])?;
    Ok(response)
}

fn match_report(battle: &Battle, data: &str) -> Option<Value> {
    let report = decrypt_battle_data(data, battle.login_time).ok()?;
    let valid = report["battleId"].as_str() == Some(&battle.id)
        && report
            .get("stageId")
            .is_none_or(|id| id.as_str() == Some(&battle.stage));
    valid.then_some(report)
}

fn marked_cheat(data: &Value) -> bool {
    match &data["isCheat"] {
        Value::Null | Value::Bool(false) => false,
        Value::String(flag) => !flag.is_empty() && flag != "0",
        flag => flag.as_i64() != Some(0),
    }
}

fn actions(
    package: &Package,
    battle: &Battle,
    stats: &Value,
) -> (BTreeMap<String, i64>, BTreeMap<String, i64>) {
    let profession = |character: &str| {
        if !battle.forms.contains(character) {
            return None;
        }
        crate::quest::char_profession(package, character).or_else(|| {
            let record = package.record("char_patch_table", "PatchChars", character)?;
            package
                .enum_name(crate::quest::PROFESSION_ENUM, record.i64("Profession")?)
                .map(str::to_owned)
        })
    };
    let mut skills = BTreeMap::<String, i64>::new();
    if let Some(rows) = stats["skillTrigStats"].as_array() {
        for row in rows {
            let Some(class) = row["Key"]["charId"].as_str().and_then(profession) else {
                continue;
            };
            let count = row["Value"].as_i64().unwrap_or(0).max(0);
            let value = skills.entry(class).or_default();
            *value = value.saturating_add(count);
        }
    }
    let mut damage = BTreeMap::<String, i64>::new();
    if let Some(entries) = stats["charAdvancedStats"].as_object() {
        for (character, row) in entries {
            let Some(class) = profession(character) else {
                continue;
            };
            let count = row["outputDamageTotal"]
                .as_f64()
                .or_else(|| row["outputDamageTotal"].as_str()?.parse().ok())
                .filter(|n| n.is_finite() && *n > 0.0)
                .unwrap_or(0.0) as i64;
            let value = damage.entry(class).or_default();
            *value = value.saturating_add(count);
        }
    }
    (skills, damage)
}
