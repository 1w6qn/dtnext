use crate::prelude::*;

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
    let phase = character["evolvePhase"].i64_or_zero();
    let level = character["level"].as_i64().unwrap_or(1);
    let min_phase = row.i64_or_zero("UnlockEvolvePhase");
    let min_level = row.i64("UnlockLevel").unwrap_or(1);
    phase >= min_phase && level >= min_level
}

pub fn confirmed(pkg: &Package, nodes: &Value, row: &Record<'_>) -> bool {
    let ty = some_or!(row.i64("NodeType").and_then(|n| pkg.enum_name(NODE_TYPE, n)), return false);
    let id = some_or!(row.str("NodeId"), return false);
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
        let id = some_or!(next.nonempty_str("FrontNodeId"), return true);
        let previous = some_or!(detail.dict_record("NodeUnlockData", id), return false);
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
    let inst = some_or!(owned_instance(state, char_id), return levels);
    let character = some_or!(state.get(&["troop", "chars", &inst]), return levels);
    let detail = some_or!(detail(pkg, char_id), return levels);
    let rows = some_or!(detail.list("MasterNodeData"), return levels);
    let nodes = state
        .get(&["troop", "spOperator", char_id])
        .unwrap_or(Value::Null);
    for row in rows.records().filter_map(|row| row.table("Value")) {
        let id = some_or!(row.str("NodeId"), continue);
        let node = some_or!(detail.dict_record("NodeUnlockData", id), continue);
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
