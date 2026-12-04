//! 特勤干员培训：常驻干员等级、培训节点和特勤任务经验共用同一成长曲线。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::char_growth::{reconcile_equips, reconcile_skills};
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use crate::equip::catalog::char_equips;
use crate::mission::collection::{record_operator, OperatorEvent};
use crate::RuleError;

pub(crate) const TABLE: &str = "special_operator_table";
const NODE_TYPE: &str = "enum__Torappu_SpecialOperatorDetailNodeType";
// 电弧、机械师 PRTS 培训说明；经验阶梯从内容包读取。
const EXPERIENCE_PER_SCORE: i64 = 27;

fn find_row<'a>(root: &Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    let list = root.list(field)?;
    (0..list.len())
        .filter_map(|i| list.table(i))
        .find(|entry| entry.str("Key") == Some(key))?
        .table("Value")
}

pub(crate) fn is_special_operator(pkg: &Package, char_id: &str) -> bool {
    pkg.record(TABLE, "OperatorBasicData", char_id).is_some()
}

pub(crate) fn owned_instance(state: &mut PlayerState, char_id: &str) -> Option<String> {
    let chars = state.object_keys(&["troop", "chars"])?;
    chars.into_iter().find(|inst| {
        state
            .get_str(&["troop", "chars", inst, "charId"])
            .as_deref()
            == Some(char_id)
    })
}

fn detail<'a>(pkg: &'a Package, char_id: &str) -> Option<Record<'a>> {
    pkg.record(TABLE, "OperatorDetailData", char_id)
}

fn reaches(character: &Value, row: &Record<'_>) -> bool {
    let phase = character["evolvePhase"].as_i64().unwrap_or(0);
    let level = character["level"].as_i64().unwrap_or(1);
    let min_phase = row.i64("UnlockEvolvePhase").unwrap_or(0);
    let min_level = row.i64("UnlockLevel").unwrap_or(1);
    phase >= min_phase && level >= min_level
}

fn confirmed(pkg: &Package, nodes: &Value, row: &Record<'_>) -> bool {
    let Some(ty) = row
        .i64("NodeType")
        .and_then(|n| pkg.enum_name(NODE_TYPE, n))
    else {
        return false;
    };
    let Some(id) = row.str("NodeId") else {
        return false;
    };
    let state = &nodes[ty][id]["state"];
    state.as_i64() == Some(1) || state.as_str() == Some("CONFIRMED")
}

fn front_satisfied(
    pkg: &Package,
    detail: &Record<'_>,
    nodes: &Value,
    character: &Value,
    node: &Record<'_>,
) -> bool {
    let mut next = *node;
    // 纯条件节点由阶段实时推出，不要求玩家先点击；限制步数以拒绝坏表环。
    for _ in 0..128 {
        let Some(id) = next.str("FrontNodeId").filter(|id| !id.is_empty()) else {
            return true;
        };
        let Some(previous) = find_row(detail, "NodeUnlockData", id) else {
            return false;
        };
        if confirmed(pkg, nodes, &previous) {
            return true;
        }
        if !previous.bool("IfAutoUnlock").unwrap_or(false) || !reaches(character, &previous) {
            return false;
        }
        next = previous;
    }
    false
}

pub fn unlock_training_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    inst: &str,
    id: &str,
) -> Result<bool, RuleError> {
    let path = ["troop", "chars", inst];
    let character = state
        .get(&path)
        .ok_or_else(|| RuleError::bad_request("干员实例不存在"))?;
    let char_id = character["charId"].as_str().unwrap_or_default();
    let detail =
        detail(pkg, char_id).ok_or_else(|| RuleError::bad_request("该干员没有特勤培训"))?;
    let node = find_row(&detail, "NodeUnlockData", id)
        .ok_or_else(|| RuleError::bad_request("未知特勤培训节点"))?;
    let ty = node
        .i64("NodeType")
        .and_then(|n| pkg.enum_name(NODE_TYPE, n))
        .ok_or_else(|| RuleError::internal("特勤培训节点缺少类型"))?;
    let node_path = ["troop", "spOperator", char_id];
    let nodes = state.get(&node_path).unwrap_or(Value::Null);
    if confirmed(pkg, &nodes, &node) {
        return Ok(false);
    }
    if !reaches(&character, &node) || !front_satisfied(pkg, &detail, &nodes, &character, &node) {
        return Err(RuleError::bad_request("尚未满足培训节点的等级或前置条件"));
    }
    if let Some(mission) = node.str("UnlockTaskId").filter(|id| !id.is_empty()) {
        if !crate::mission::special_training_completed(state, pkg, char_id, mission) {
            return Err(RuleError::bad_request("尚未完成该节点的特勤培训任务"));
        }
    }

    let mut candidate = state.fork();
    match ty {
        "EVOLVE" => {
            let phase = find_row(&detail, "EvolveNodeData", id)
                .and_then(|row| row.i64("ToEvolvePhase"))
                .filter(|phase| (1..=2).contains(phase))
                .ok_or_else(|| RuleError::internal("特勤精英化节点缺少目标阶段"))?;
            let current = character["evolvePhase"].as_i64().unwrap_or(0);
            if current < phase {
                if current + 1 != phase {
                    return Err(RuleError::bad_request("不能跳过特勤精英阶段"));
                }
                candidate.set_i64(&["troop", "chars", inst, "evolvePhase"], phase)?;
                candidate.set_i64(&["troop", "chars", inst, "level"], 1)?;
                candidate.set_i64(&["troop", "chars", inst, "exp"], 0)?;
                let inst = inst
                    .parse::<i64>()
                    .map_err(|_| RuleError::bad_request("干员实例编号无效"))?;
                reconcile_skills(&mut candidate, pkg, inst, char_id)?;
                reconcile_equips(&mut candidate, inst, char_id, &char_equips(pkg, char_id))?;
                crate::mission::on_evolve_char(&mut candidate, pkg, phase)?;
                record_operator(&mut candidate, pkg, now, inst, OperatorEvent::Evolve { previous: current })?;
            }
        }
        "UNIEQUIP" => {
            let row = find_row(&detail, "UniEquipNodeData", id)
                .ok_or_else(|| RuleError::internal("特勤模组节点缺少配置"))?;
            let equip = row
                .str("UniEquipId")
                .ok_or_else(|| RuleError::internal("特勤模组缺少 ID"))?;
            let level = row
                .i64("EquipLevel")
                .filter(|level| (1..=3).contains(level))
                .ok_or_else(|| RuleError::internal("特勤模组等级无效"))?;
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
            let row = find_row(&detail, "SkillNodeData", id)
                .ok_or_else(|| RuleError::internal("特勤技能节点缺少配置"))?;
            let level = row.i64("SkillLevel").unwrap_or(1);
            let specialization = row.i64("SkillSpLevel").unwrap_or(0);
            let existing = character["mainSkillLvl"].as_i64().unwrap_or(1);
            if level > existing {
                candidate.set_i64(&["troop", "chars", inst, "mainSkillLvl"], level)?;
                crate::mission::on_upgrade_skill(&mut candidate, pkg, level)?;
                let inst_id = inst.parse::<i64>()
                    .map_err(|_| RuleError::bad_request("干员实例编号无效"))?;
                record_operator(&mut candidate, pkg, now, inst_id, OperatorEvent::Skill { previous: existing })?;
            }
            if specialization > 0 {
                let skill_id = row
                    .str("SkillKey")
                    .ok_or_else(|| RuleError::internal("特勤技能缺少 ID"))?;
                let mut skills = character["skills"].as_array().cloned().unwrap_or_default();
                let skill = skills
                    .iter_mut()
                    .find(|skill| skill["skillId"].as_str() == Some(skill_id))
                    .ok_or_else(|| RuleError::internal("干员技能状态缺失"))?;
                let before = skill["specializeLevel"].as_i64().unwrap_or(0);
                if specialization > before {
                    skill["specializeLevel"] = json!(specialization);
                    candidate.set_value(&["troop", "chars", inst, "skills"], json!(skills))?;
                    crate::mission::on_upgrade_specialization(&mut candidate, pkg, specialization)?;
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
    *state = candidate;
    Ok(true)
}

fn sync_automatic_equips(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    char_id: &str,
    inst: &str,
) -> Result<(), RuleError> {
    let Some(rows) = detail.list("UniEquipNodeData") else {
        return Ok(());
    };
    let character = state.get(&["troop", "chars", inst]).unwrap_or_default();
    let nodes = state
        .get(&["troop", "spOperator", char_id])
        .unwrap_or_default();
    for row in (0..rows.len())
        .filter_map(|i| rows.table(i))
        .filter_map(|row| row.table("Value"))
    {
        let (Some(id), Some(equip)) = (row.str("NodeId"), row.str("UniEquipId")) else {
            continue;
        };
        let Some(node) = find_row(detail, "NodeUnlockData", id) else {
            continue;
        };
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
            .max(row.i64("EquipLevel").unwrap_or(1));
        state.set_value(&path, json!({"hide":0,"locked":0,"level":level}))?;
    }
    Ok(())
}

fn phase_limit(pkg: &Package, char_id: &str, phase: i64) -> Option<i64> {
    let row = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    row.list("Phases")?
        .table(usize::try_from(phase).ok()?)?
        .i64("MaxLevel")
        .filter(|&value| value > 0)
}

pub(crate) fn can_gain_exp(state: &mut PlayerState, pkg: &Package, char_id: &str) -> bool {
    let Some(inst) = owned_instance(state, char_id) else {
        return false;
    };
    if !is_special_operator(pkg, char_id) {
        return false;
    }
    let phase = state
        .get_i64(&["troop", "chars", &inst, "evolvePhase"])
        .unwrap_or(0);
    let level = state
        .get_i64(&["troop", "chars", &inst, "level"])
        .unwrap_or(1);
    phase_limit(pkg, char_id, phase).is_some_and(|limit| level < limit)
}

pub(crate) fn gain_exp(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_id: &str,
    amount: i64,
) -> Result<i64, RuleError> {
    if amount <= 0 {
        return Ok(0);
    }
    let Some(detail) = detail(pkg, char_id) else {
        return Ok(0);
    };
    let Some(inst) = owned_instance(state, char_id) else {
        return Ok(0);
    };
    let phase = state
        .get_i64(&["troop", "chars", &inst, "evolvePhase"])
        .unwrap_or(0);
    let mut level = state
        .get_i64(&["troop", "chars", &inst, "level"])
        .unwrap_or(1)
        .max(1);
    let level_before = level;
    let Some(cap) = phase_limit(pkg, char_id, phase) else {
        return Ok(0);
    };
    if level >= cap {
        return Ok(0);
    }
    let rows = detail
        .int_lists("SpecialOperatorExpMap")
        .ok_or_else(|| RuleError::internal("缺少特勤经验曲线"))?;
    let row = rows
        .get(phase as usize)
        .ok_or_else(|| RuleError::internal("缺少精英阶段特勤经验曲线"))?;
    let xp_path = ["troop", "chars", &inst, "exp"];
    let previous = state.get_i64(&xp_path).unwrap_or(0).max(0);
    let mut remaining = previous.saturating_add(amount);
    while level < cap {
        let cost = row
            .get((level - 1) as usize)
            .copied()
            .filter(|&n| n > 0)
            .ok_or_else(|| RuleError::internal("特勤经验曲线缺少等级"))?;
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
            crate::mission::on_char_upgrade(state, pkg, inst)?;
            record_operator(state, pkg, now, inst, OperatorEvent::Level { previous: level_before })?;
        }
    }
    crate::mission::on_collection_char_training(state, pkg, now, 0, awarded)?;
    Ok(awarded)
}

pub(crate) fn settle_exp(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    mode: &str,
    score: i64,
) -> Result<Vec<Value>, RuleError> {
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
        let Some(inst) = owned_instance(state, &id) else {
            continue;
        };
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
        .filter(|id| is_special_operator(pkg, id) && owned_instance(state, id).is_some())
    {
        return Some(id);
    }
    let default = pkg
        .root_record(TABLE, "clz_Torappu_SpecialOperatorTable")
        .and_then(|root| root.table("ConstData"))
        .and_then(|row| row.str("PinnedSpecialOperator"));
    if let Some(id) = default.filter(|id| owned_instance(state, id).is_some()) {
        return Some(id.to_owned());
    }
    pkg.keys(TABLE, "OperatorBasicData")
        .unwrap_or_default()
        .into_iter()
        .find(|id| owned_instance(state, id).is_some())
}

pub fn pin(state: &mut PlayerState, pkg: &Package, inst: &str) -> Result<bool, RuleError> {
    let Some(char_id) = state.get_str(&["troop", "chars", inst, "charId"]) else {
        return Ok(false);
    };
    if !is_special_operator(pkg, &char_id) {
        return Ok(false);
    }
    Ok(state.set_value(&["mission", "pinnedSpecialOperator"], json!(char_id))?)
}

/// UI 自动生效的精通按已拥有角色阶段计算；手动节点仅认服务端已确认的记录。
pub(crate) fn mastery_levels(
    state: &mut PlayerState,
    pkg: &Package,
    char_id: &str,
) -> std::collections::BTreeMap<String, i64> {
    let mut levels = std::collections::BTreeMap::new();
    let Some(inst) = owned_instance(state, char_id) else {
        return levels;
    };
    let Some(character) = state.get(&["troop", "chars", &inst]) else {
        return levels;
    };
    let Some(detail) = detail(pkg, char_id) else {
        return levels;
    };
    let Some(rows) = detail.list("MasterNodeData") else {
        return levels;
    };
    let nodes = state
        .get(&["troop", "spOperator", char_id])
        .unwrap_or(Value::Null);
    for row in (0..rows.len())
        .filter_map(|i| rows.table(i))
        .filter_map(|row| row.table("Value"))
    {
        let Some(id) = row.str("NodeId") else {
            continue;
        };
        let Some(node) = find_row(&detail, "NodeUnlockData", id) else {
            continue;
        };
        let active = confirmed(pkg, &nodes, &node)
            || (node.bool("IfAutoUnlock") == Some(true)
                && reaches(&character, &node)
                && front_satisfied(pkg, &detail, &nodes, &character, &node));
        if active {
            if let (Some(master), Some(level)) = (row.str("MasterId"), row.i64("Level")) {
                let best = levels.entry(master.to_owned()).or_insert(0);
                *best = (*best).max(level);
            }
        }
    }
    levels
}

/// 从同一主题的已结算事实回算任务。难度、结局、分队和招募条件必须在同一桶命中。
pub(crate) fn training_value(
    pkg: &Package,
    template: &str,
    params: &[String],
    totals: &Value,
) -> i64 {
    use std::collections::BTreeSet;
    let p = |i: usize| params.get(i).map(String::as_str).unwrap_or("");
    let n = |i| p(i).parse::<i64>().unwrap_or(0);
    if p(0) != "1" {
        return 0;
    }
    let any_mode = matches!(
        template,
        "Rlv2RecruitSpecificChar" | "Rlv2UpgradeSpecificChar" | "Rlv2GainItem" | "Rlv2ShopRecycle"
    );
    let by_band = matches!(template, "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt");
    let (mode, minimum) = if any_mode {
        ("", 0)
    } else if by_band {
        ("NORMAL", n(2))
    } else {
        (p(2), n(3))
    };
    let buckets = totals["modes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| any_mode || key.as_str() == mode)
        .flat_map(|(_, rows)| rows.as_object().into_iter().flatten())
        .filter(|(key, _)| key.parse::<i64>().is_ok_and(|grade| grade >= minimum))
        .map(|(_, row)| row);
    let detail = by_band
        .then(|| pkg.record("roguelike_topic_table", "Details", p(1)))
        .flatten();
    let positive = |value: &Value| value.as_i64().unwrap_or(0) > 0;
    let mut bands = BTreeSet::new();
    let mut progress = 0_i64;
    for row in buckets {
        let count = |key| row[key].as_i64().unwrap_or(0);
        let delta = match template {
            "Rlv2PassZoneSpec" => row["zones"][p(5)].as_i64().unwrap_or(0),
            "Rlv2PassNodeSpec" => p(4)
                .split(',')
                .map(|ty| row["nodes"][ty].as_i64().unwrap_or(0))
                .fold(0, i64::saturating_add),
            "Rlv2CandleTimes" => count("candleTimes"),
            "Rlv2SpZoneSteps" => count("spZoneSteps"),
            "Rlv2MoveCostAp" => count("moveAp"),
            "Rlv2MeetBandit" => count("bandits"),
            "Rlv2RecruitSpecificChar" => row["recruits"][p(2)].as_i64().unwrap_or(0),
            "Rlv2UpgradeSpecificChar" => row["upgrades"][p(2)].as_i64().unwrap_or(0),
            "Rlv2GainItem" => row["items"][p(2)].as_i64().unwrap_or(0),
            "Rlv2ShopRecycle" => row["recycles"][p(1)].as_i64().unwrap_or(0),
            "Rlv2EliteBattleWithChar" => row["eliteWithChar"][p(4)].as_i64().unwrap_or(0),
            "Rlv2StageSimpleEventMore" => row["stageEvents"][p(4)][p(5)].as_i64().unwrap_or(0),
            _ => 0,
        };
        progress = progress.saturating_add(delta);

        for (ending, outcome) in row["endings"].as_object().into_iter().flatten() {
            for (band, record) in outcome["bands"].as_object().into_iter().flatten() {
                if !positive(&record["count"]) {
                    continue;
                }
                match template {
                    "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt"
                        if !band.is_empty()
                            && (template == "Rlv2BandGradeCnt" || ending == p(4)) =>
                    {
                        let base = detail
                            .as_ref()
                            .and_then(|detail| find_row(detail, "BandRef", band))
                            .and_then(|row| row.str("NormalBandId"))
                            .filter(|base| !base.is_empty())
                            .unwrap_or(band);
                        bands.insert(base);
                    }
                    "Rlv2EndingModeGrade" if ending == p(4) => progress = 1,
                    "Rlv2EndingWithBandChar"
                        if p(4).split(',').any(|id| id == band)
                            && positive(&record["recruited"][p(5)]["count"]) =>
                    {
                        progress = 1;
                    }
                    "Rlv2EndingWithCharPassSpBattle" | "Rlv2EndingWithCandleChar"
                        if ending == p(6) =>
                    {
                        let member = &record["recruited"][p(4)];
                        let key = if template == "Rlv2EndingWithCandleChar" {
                            "maxCandleChars"
                        } else {
                            "maxSpBattles"
                        };
                        if positive(&member["count"]) && member[key].as_i64().unwrap_or(0) >= n(5) {
                            progress = 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if by_band {
        bands.len() as i64
    } else {
        progress.max(0)
    }
}
