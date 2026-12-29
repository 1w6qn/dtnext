use dtnext_rules_core::prelude::*;
use dtnext_rules_core::special_operator::{
    confirmed, detail, front_satisfied, mastery_levels, reaches, NODE_TYPE, TABLE,
};
pub(crate) use dtnext_rules_core::special_operator::is_special_operator;

use crate::char_growth::{reconcile_equips, reconcile_skills};
use crate::equip::catalog::char_equips;
use dtnext_rules_core::mission::collection::{record_operator, OperatorEvent};
use dtnext_rules_core::mission::{
    state_of, MISSION_STATE_CLAIMED, MISSION_TABLE, SPECIAL_OPERATOR_MISSION_TYPE,
};
use super::mission::progress::SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE;

// 电弧、机械师 PRTS 培训说明；经验阶梯从内容包读取。
const EXPERIENCE_PER_SCORE: i64 = 27;

pub(crate) fn sync_mission_group(
    state: &mut PlayerState, pkg: &Package, bucket: &str, group: &str,
) -> RuleResult<bool> {
    let path = ["mission", "missionGroups", group];
    if state.get_i64(&path) == Some(1) {
        return Ok(false);
    }
    let record = match bucket {
        SPECIAL_OPERATOR_MISSION_TYPE => pkg.record(TABLE, "NodeUnlockMissionGroup", group),
        SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE => pkg.record(MISSION_TABLE, "SoCharMissionGroupInfo", group),
        _ => None,
    };
    let ids = record.and_then(|row| row.list("MissionIds")).filter(|ids| !ids.is_empty())
        .or_internal("缺少特勤任务组清单")?;
    let complete = (0..ids.len()).all(|i| ids.str(i)
        .is_some_and(|id| state_of(state, bucket, id) == MISSION_STATE_CLAIMED));
    Ok(state.set_i64(&path, i64::from(complete))?)
}

pub fn unlock_training_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    inst: &str,
    id: &str,
) -> RuleResult<bool> {
    let path = ["troop", "chars", inst];
    let character = state.get(&path).or_bad_request("干员实例不存在")?;
    let char_id = character["charId"].str_or_empty();
    let detail =
        detail(pkg, char_id).or_bad_request("该干员没有特勤培训")?;
    let node = detail.dict_record("NodeUnlockData", id).or_bad_request("未知特勤培训节点")?;
    let ty = node
        .i64("NodeType").and_then(|n| pkg.enum_name(NODE_TYPE, n)).or_internal("特勤培训节点缺少类型")?;
    let node_path = ["troop", "spOperator", char_id];
    let nodes = state.get(&node_path).unwrap_or(Value::Null);
    if confirmed(pkg, &nodes, &node) {
        return Ok(false);
    }
    if !reaches(&character, &node) || !front_satisfied(pkg, &detail, &nodes, &character, &node) {
        return Err(RuleError::bad_request("尚未满足培训节点的等级或前置条件"));
    }
    let mission = node.nonempty_str("UnlockTaskId");
    if let Some(mission) = mission {
        if !crate::mission::progress::special_training_completed(state, pkg, char_id, mission) {
            return Err(RuleError::bad_request("尚未完成该节点的特勤培训任务"));
        }
    }

    let mut candidate = state.fork();
    match ty {
        "EVOLVE" => {
            let phase = detail.dict_record("EvolveNodeData", id)
                .and_then(|row| row.i64("ToEvolvePhase"))
                .filter(|phase| (1..=2).contains(phase)).or_internal("特勤精英化节点缺少目标阶段")?;
            let current = character["evolvePhase"].i64_or_zero();
            if current < phase {
                RuleError::reject_if(current + 1 != phase, "不能跳过特勤精英阶段")?;
                candidate.set_i64(&["troop", "chars", inst, "evolvePhase"], phase)?;
                candidate.set_i64(&["troop", "chars", inst, "level"], 1)?;
                candidate.set_i64(&["troop", "chars", inst, "exp"], 0)?;
                let inst = inst
                    .parse::<i64>()
                    .map_err(|_| RuleError::bad_request("干员实例编号无效"))?;
                reconcile_skills(&mut candidate, pkg, inst, char_id)?;
                reconcile_equips(&mut candidate, inst, char_id, &char_equips(pkg, char_id))?;
                crate::mission::progress::on_evolve_char(&mut candidate, pkg, phase)?;
                record_operator(&mut candidate, pkg, now, inst, OperatorEvent::Evolve { previous: current })?;
            }
        }
        "UNIEQUIP" => {
            let row = detail.dict_record("UniEquipNodeData", id).or_internal("特勤模组节点缺少配置")?;
            let equip = row.str("UniEquipId").or_internal("特勤模组缺少 ID")?;
            let level = row
                .i64("EquipLevel").filter(|level| (1..=3).contains(level)).or_internal("特勤模组等级无效")?;
            let path = ["troop", "chars", inst, "equip", equip];
            let mut item = candidate
                .get(&path)
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            let previous = item["level"].as_i64().unwrap_or(1);
            item["level"] = json!(previous.max(level));
            item["locked"] = json!(0);
            item["hide"] = json!(0);
            candidate.set_value(&path, item)?;
        }
        "SKILL" => {
            let row = detail.dict_record("SkillNodeData", id).or_internal("特勤技能节点缺少配置")?;
            let level = row.require_i64("SkillLevel")?;
            let specialization = row.require_i64("SkillSpLevel")?;
            let existing = character["mainSkillLvl"].as_i64().unwrap_or(1);
            if level > existing {
                candidate.set_i64(&["troop", "chars", inst, "mainSkillLvl"], level)?;
                dtnext_rules_core::mission::on_upgrade_skill(&mut candidate, pkg, level)?;
                let inst_id = inst.parse::<i64>()
                    .map_err(|_| RuleError::bad_request("干员实例编号无效"))?;
                record_operator(&mut candidate, pkg, now, inst_id, OperatorEvent::Skill { previous: existing })?;
            }
            if specialization > 0 {
                let skill_id = row.str("SkillKey").or_internal("特勤技能缺少 ID")?;
                let mut skills = character["skills"].as_array().cloned().unwrap_or_default();
                let skill = skills
                    .iter_mut()
                    .find(|skill| skill["skillId"].as_str() == Some(skill_id))
                    .or_internal("干员技能状态缺失")?;
                let before = skill["specializeLevel"].i64_or_zero();
                if specialization > before {
                    skill["specializeLevel"] = json!(specialization);
                    candidate.set_value(&["troop", "chars", inst, "skills"], json!(skills))?;
                    dtnext_rules_core::mission::on_upgrade_specialization(&mut candidate, pkg, specialization)?;
                }
            }
        }
        // 天赋本身随原版干员阶段生效；精通在下方重新投影。
        "TALENT" | "MASTER" => {}
        _ => return Err(RuleError::bad_request("无效的培训节点类型")),
    }
    candidate.set_value(
        &["troop", "spOperator", char_id, ty, id],
        json!({
            "id":id,"state":1,"type":ty,
        }),
    )?;
    let masters = mastery_levels(&mut candidate, pkg, char_id);
    if !masters.is_empty() {
        candidate.set_value(&["troop", "chars", inst, "master"], json!(masters))?;
    }
    for (master, theme, band) in [
        ("master_radian_2", "rogue_5", "rogue_5_band_4"),
        ("master_mcnist_5", "rogue_6", "rogue_6_band_22"),
    ] {
        if masters.get(master).is_some_and(|&level| level > 0) {
            let path = ["rlv2", "outer", theme, "collect", "band", band];
            if candidate
                .get_i64(&["rlv2", "outer", theme, "collect", "band", band, "state"])
                .unwrap_or(0)
                == 0
            {
                candidate.set_value(&path, json!({"state":1,"progress":null}))?;
            }
        }
    }
    if ty == "EVOLVE" {
        sync_automatic_equips(&mut candidate, pkg, &detail, char_id, inst)?;
    }
    if let Some(mission) = mission {
        candidate.set_i64(&["mission", "missions", SPECIAL_OPERATOR_MISSION_TYPE, mission, "state"],
            MISSION_STATE_CLAIMED)?;
        sync_mission_group(&mut candidate, pkg, SPECIAL_OPERATOR_MISSION_TYPE, char_id)?;
    }
    *state = candidate;
    Ok(true)
}

fn sync_automatic_equips(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    char_id: &str,
    inst: &str,
) -> RuleResult {
    let rows = some_or!(detail.list("UniEquipNodeData"), return Ok(()));
    let character = state.get(&["troop", "chars", inst]).unwrap_or_default();
    let nodes = state
        .get(&["troop", "spOperator", char_id])
        .unwrap_or_default();
    for row in rows.records().filter_map(|row| row.table("Value")) {
        let (Some(id), Some(equip)) = (row.str("NodeId"), row.str("UniEquipId")) else {
            continue;
        };
        let node = some_or!(detail.dict_record("NodeUnlockData", id), continue);
        if node.bool("IfAutoUnlock") != Some(true)
            || !reaches(&character, &node)
            || !front_satisfied(pkg, detail, &nodes, &character, &node)
        {
            continue;
        }
        let path = ["troop", "chars", inst, "equip", equip];
        let current = state.get(&path).unwrap_or_default();
        let level = current["level"]
            .as_i64()
            .unwrap_or(1)
            .max(row.require_i64("EquipLevel")?);
        state.set_value(&path, json!({"hide":0,"locked":0,"level":level}))?;
    }
    Ok(())
}

pub(crate) fn can_gain_exp(state: &mut PlayerState, pkg: &Package, char_id: &str) -> bool {
    let inst = some_or!(state.character_key(char_id), return false);
    if !is_special_operator(pkg, char_id) {
        return false;
    }
    let phase = state.get_i64_or_zero(&["troop", "chars", &inst, "evolvePhase"]);
    let level = state
        .get_i64(&["troop", "chars", &inst, "level"])
        .unwrap_or(1);
    dtnext_rules_core::character::level_cap(pkg, char_id, phase).is_some_and(|limit| level < limit)
}

pub(crate) fn gain_exp(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_id: &str,
    amount: i64,
) -> RuleResult<i64> {
    if amount <= 0 {
        return Ok(0);
    }
    let detail = some_or!(detail(pkg, char_id), return Ok(0));
    let inst = some_or!(state.character_key(char_id), return Ok(0));
    let phase = state.get_i64_or_zero(&["troop", "chars", &inst, "evolvePhase"]);
    let mut level = state
        .get_i64(&["troop", "chars", &inst, "level"])
        .unwrap_or(1)
        .max(1);
    let level_before = level;
    let cap = some_or!(dtnext_rules_core::character::level_cap(pkg, char_id, phase), return Ok(0));
    if level >= cap {
        return Ok(0);
    }
    let rows = detail.int_lists("SpecialOperatorExpMap").or_internal("缺少特勤经验曲线")?;
    let row = rows.get(phase as usize).or_internal("缺少精英阶段特勤经验曲线")?;
    let xp_path = ["troop", "chars", &inst, "exp"];
    let previous = state.get_i64_or_zero(&xp_path).max(0);
    let mut remaining = previous.saturating_add(amount);
    while level < cap {
        let cost = row
            .get((level - 1) as usize).copied().filter(|&n| n > 0).or_internal("特勤经验曲线缺少等级")?;
        if remaining < cost {
            break;
        }
        remaining -= cost;
        level += 1;
    }
    let awarded = if level >= cap {
        amount.saturating_sub(remaining)
    } else {
        amount
    };
    state.set_i64(&["troop", "chars", &inst, "level"], level)?;
    state.set_i64(&xp_path, if level >= cap { 0 } else { remaining })?;
    if level > level_before {
        if let Ok(inst) = inst.parse() {
            crate::mission::progress::on_char_upgrade(state, pkg, inst)?;
            record_operator(state, pkg, now, inst, OperatorEvent::Level { previous: level_before })?;
        }
    }
    dtnext_rules_core::mission::on_collection_char_training(state, pkg, now, 0, awarded)?;
    Ok(awarded)
}

pub(crate) fn settle_exp(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    mode: &str,
    score: i64,
) -> RuleResult<Vec<Value>> {
    let mut projected = Vec::new();
    if mode != "NORMAL" || score <= 0 {
        return Ok(projected);
    }
    for id in pkg.keys(TABLE, "OperatorBasicData").unwrap_or_default() {
        if !pkg
            .record(TABLE, "OperatorBasicData", &id)
            .is_some_and(|row| row.str("TargetId") == Some(theme))
        {
            continue;
        }
        let inst = some_or!(state.character_key(&id), continue);
        let mut before = [0, 0];
        for (i, key) in ["level", "exp"].into_iter().enumerate() {
            before[i] = state
                .get_i64(&["troop", "chars", &inst, key])
                .unwrap_or(i64::from(i == 0));
        }
        let actual = gain_exp(state, pkg, now, &id, score.saturating_mul(EXPERIENCE_PER_SCORE))?;
        if actual > 0 {
            projected.push(json!({
                "instId": inst,
                "lvlBefore": before[0],
                "lvlAfter": state.get_i64(&["troop", "chars", &inst, "level"]).unwrap_or(before[0]),
                "expBefore": before[1],
                "expAfter": state.get_i64(&["troop", "chars", &inst, "exp"]).unwrap_or(before[1]),
            }));
        }
    }
    Ok(projected)
}

pub(crate) fn pinned_recipient(state: &mut PlayerState, pkg: &Package) -> Option<String> {
    if let Some(id) = state
        .get_str(&["mission", "pinnedSpecialOperator"])
        .filter(|id| is_special_operator(pkg, id) && state.owns_character(id))
    {
        return Some(id);
    }
    let default = pkg
        .root(TABLE)
        .and_then(|root| root.table("ConstData"))
        .and_then(|row| row.str("PinnedSpecialOperator"));
    if let Some(id) = default.filter(|id| state.owns_character(id)) {
        return Some(id.to_owned());
    }
    pkg.keys(TABLE, "OperatorBasicData")
        .unwrap_or_default()
        .into_iter()
        .find(|id| state.owns_character(id))
}

pub fn pin(state: &mut PlayerState, pkg: &Package, inst: &str) -> RuleResult<bool> {
    let char_id = some_or!(state.get_str(&["troop", "chars", inst, "charId"]), return Ok(false));
    if !is_special_operator(pkg, &char_id) {
        return Ok(false);
    }
    Ok(state.set_value(&["mission", "pinnedSpecialOperator"], json!(char_id))?)
}
