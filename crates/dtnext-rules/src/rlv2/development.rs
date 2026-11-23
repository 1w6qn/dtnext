//! 黑流树海局外成长「生命游戏」。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{RLV2_TABLE, buff_unlocked, current_theme};
use crate::RuleError;

const THEME: &str = "rogue_6";
const BUFF_PATH: &[&str] = &["rlv2", "outer", THEME, "buff"];

fn developments(pkg: &Package) -> Option<List<'_>> {
    pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
        .table("CustomizeData")?
        .table("Rl06")?
        .table("CommonDevelopment")?
        .list("Developments")
}

fn nodes<'a>(list: List<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    (0..list.len()).filter_map(move |i| {
        let row = list.table(i)?;
        Some((row.str("Key")?, row.table("Value")?))
    })
}

fn growth_cost(id: &str, node: &Record<'_>) -> Option<i64> {
    let cost = node.i64("TokenCost")?;
    (id.starts_with("rogue_6_outbuff_") && cost > 0).then_some(cost)
}

pub(crate) fn remaining_growth_cost(pkg: &Package, unlocked: Option<&Value>) -> i64 {
    developments(pkg)
        .into_iter()
        .flat_map(nodes)
        .filter(|(id, _)| !buff_unlocked(unlocked, id))
        .filter_map(|(id, node)| growth_cost(id, &node))
        .fold(0, i64::saturating_add)
}

fn front_reached(node: &Record<'_>, unlocked: &Value, root_allowed: bool) -> bool {
    let Some(front) = node.list("FrontNodeId") else {
        return root_allowed;
    };
    (root_allowed && front.is_empty())
        || (0..front.len()).any(|i| front.str(i).is_some_and(|id| buff_unlocked(Some(unlocked), id)))
}

fn unlock_difficulty_links(list: List<'_>, unlocked: &mut Value) {
    // PRTS r450683：溯游节点接通不花算子；EnableGrade 只限制探索中的效果。
    while let Some(id) = nodes(list)
        .filter(|(id, node)| id.starts_with("rogue_6_difficulty_") && node.i64("NodeType") == Some(3))
        .find(|(id, node)| !buff_unlocked(Some(unlocked), id) && front_reached(node, unlocked, false))
        .map(|(id, _)| id)
    {
        unlocked[id] = json!(1);
    }
}

pub fn unlock_buff(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    buff_id: &str,
) -> Result<bool, RuleError> {
    if theme != THEME || current_theme(state).is_some() {
        return Ok(false);
    }
    let Some(list) = developments(pkg) else {
        return Err(RuleError::internal("黑流树海生命游戏内容缺失"));
    };
    let Some((id, node)) = nodes(list).find(|(id, _)| *id == buff_id) else {
        return Ok(false);
    };
    let Some(cost) = growth_cost(id, &node) else {
        return Ok(false);
    };
    let Some(mut buff) = state.get(BUFF_PATH).filter(Value::is_object) else {
        return Ok(false);
    };
    let mut unlocked = buff
        .get("unlocked")
        .filter(|unlocked| unlocked.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let owned = buff.get("pointOwned").and_then(Value::as_i64).unwrap_or(0);
    if buff_unlocked(Some(&unlocked), id) || owned < cost {
        return Ok(false);
    }
    unlock_difficulty_links(list, &mut unlocked);
    if !front_reached(&node, &unlocked, true) {
        return Ok(false);
    }
    let total_cost = buff
        .get("pointCost")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .checked_add(cost)
        .ok_or_else(|| RuleError::internal("生命游戏累计消耗超出范围"))?;
    unlocked[id] = json!(1);
    unlock_difficulty_links(list, &mut unlocked);
    buff["pointOwned"] = json!(owned - cost);
    buff["pointCost"] = json!(total_cost);
    buff["unlocked"] = unlocked;
    state.set_value(BUFF_PATH, buff)?;
    Ok(true)
}
