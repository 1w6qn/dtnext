//! 特勤干员持有情况、培训节点条件与精通等级查询。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::Value;

pub use crate::tables::SPECIAL_OPERATOR_TABLE as TABLE;
pub const NODE_TYPE: &str = "enum__Torappu_SpecialOperatorDetailNodeType";

pub fn is_special_operator(pkg: &Package, char_id: &str) -> bool {
    pkg.record(TABLE, "OperatorBasicData", char_id).is_some()
}

pub fn owned_instance(state: &mut PlayerState, char_id: &str) -> Option<String> {
    state.object_rows(&["troop", "chars"])?
        .filter(|(_, row)| row.get_str("charId").as_deref() == Some(char_id))
        .map(|(inst, _)| inst.as_ref())
        .min()
        .map(str::to_owned)
}

pub fn detail<'a>(pkg: &'a Package, char_id: &str) -> Option<Record<'a>> {
    pkg.record(TABLE, "OperatorDetailData", char_id)
}

pub fn reaches(character: &Value, row: &Record<'_>) -> bool {
    let phase = character["evolvePhase"].as_i64().unwrap_or(0);
    let level = character["level"].as_i64().unwrap_or(1);
    let min_phase = row.i64("UnlockEvolvePhase").unwrap_or(0);
    let min_level = row.i64("UnlockLevel").unwrap_or(1);
    phase >= min_phase && level >= min_level
}

pub fn confirmed(pkg: &Package, nodes: &Value, row: &Record<'_>) -> bool {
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

pub fn front_satisfied(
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
        let Some(previous) = detail.dict_record("NodeUnlockData", id) else {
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

/// UI 自动生效的精通按已拥有角色阶段计算；手动节点仅认服务端已确认的记录。
pub fn mastery_levels(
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
    for row in rows.records().filter_map(|row| row.table("Value")) {
        let Some(id) = row.str("NodeId") else {
            continue;
        };
        let Some(node) = detail.dict_record("NodeUnlockData", id) else {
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
