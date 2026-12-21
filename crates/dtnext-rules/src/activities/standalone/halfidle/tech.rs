use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{entries, strings, Content, Progress};
use crate::RuleError;

const UNRESTRICTED_ASSIST: &str = "node_4_5";
const ASSIST_SLOT_NODES: [&str; 3] = ["node_4_1", "node_4_2", UNRESTRICTED_ASSIST];

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Tech {
    pub(super) unlock: Vec<String>,
}

impl Tech {
    fn has(&self, node: &str) -> bool {
        self.unlock.iter().any(|unlocked| unlocked == node)
    }
}

pub(super) fn assist_slots(tech: &Tech, content: &Content<'_>) -> Result<usize, RuleError> {
    let base = content
        .constants
        .i64("AssistBaseNum")
        .filter(|base| (0..=4).contains(base))
        .ok_or_else(|| RuleError::internal("次生预案助战初始槽位配置无效"))?;
    let bonus = ASSIST_SLOT_NODES
        .iter()
        .filter(|node| tech.has(node))
        .count();
    Ok((base as usize + bonus).min(4))
}

pub(super) fn sync_assists(progress: &mut Progress, content: &Content<'_>) -> Result<(), RuleError> {
    let slots = assist_slots(&progress.tech, content)?;
    if progress.troop.assist.len() < slots {
        progress.troop.assist.resize(slots, Value::Null);
    }
    progress.troop.extra_assist |= progress.tech.has(UNRESTRICTED_ASSIST);
    Ok(())
}

pub(super) fn initialize(progress: &mut Progress, content: &Content<'_>) {
    for (plot, data) in entries(content.detail.list("PlotData")) {
        if data.bool("InitUnlock") == Some(true)
            && !progress.troop.trap.iter().any(|unlocked| unlocked == plot)
        {
            progress.troop.trap.push(plot.to_owned());
        }
    }
}

pub(super) fn unlock(
    progress: &mut Progress,
    content: &Content<'_>,
    node: &str,
) -> Result<(Value, BTreeMap<String, i64>), RuleError> {
    let config = content.detail.dict_record("TechTreeData", node)
        .ok_or_else(|| RuleError::bad_request("营建策略节点不存在"))?;
    if progress.tech.has(node) {
        return Err(RuleError::bad_request("营建策略节点已点亮"));
    }
    if strings(config.list("PrevNodeId")).any(|id| !progress.tech.has(id)) {
        return Err(RuleError::bad_request("请先点亮所有前置营建策略节点"));
    }
    let cost_key = content
        .constants
        .str("TechCostItemId")
        .and_then(|id| content.item_key(id))
        .ok_or_else(|| RuleError::internal("次生预案缺少营建策略消耗道具"))?;
    let cost = config.i64("TokenCost").unwrap_or_default();
    if cost < 0 {
        return Err(RuleError::internal("次生预案营建策略消耗配置无效"));
    }
    let stock = progress
        .inventory
        .get(cost_key)
        .copied()
        .unwrap_or_default();
    if stock < cost {
        return Err(RuleError::bad_request("策略信标不足"));
    }

    let reward = item_reward(node)
        .map(|(id, count)| {
            let key = content
                .item_key(id)
                .ok_or_else(|| RuleError::internal("次生预案缺少营建策略奖励道具"))?;
            let stock_after_cost = if key == cost_key {
                stock - cost
            } else {
                progress.inventory.get(key).copied().unwrap_or_default()
            };
            let total = stock_after_cost
                .checked_add(count)
                .ok_or_else(|| RuleError::internal("次生预案营建策略奖励超出库存范围"))?;
            Ok::<_, RuleError>((key, count, total))
        })
        .transpose()?;
    let plot = plot_reward(node);
    if plot.is_some_and(|id| content.detail.dict_record("PlotData", id).is_none()) {
        return Err(RuleError::internal("次生预案缺少营建策略生产模块"));
    }

    if cost > 0 {
        progress.inventory.insert(cost_key.to_owned(), stock - cost);
    }
    let mut items = Vec::new();
    let mut gained = BTreeMap::new();
    if let Some((key, count, total)) = reward {
        progress.inventory.insert(key.to_owned(), total);
        gained.insert(key.to_owned(), count);
        items.push(json!({"itemId": key, "count": count}));
    }
    let mut traps = Vec::new();
    if let Some(plot) =
        plot.filter(|plot| !progress.troop.trap.iter().any(|id| id.as_str() == *plot))
    {
        progress.troop.trap.push(plot.to_owned());
        traps.push(plot);
    }
    progress.tech.unlock.push(node.to_owned());
    if ASSIST_SLOT_NODES.contains(&node) {
        sync_assists(progress, content)?;
    }
    Ok((json!({"items": items, "traps": traps}), gained))
}

// 2025 国服节点的直接发放记录，见 TechTreeData.Effect 与 PRTS「次生预案」营建策略。
fn item_reward(node: &str) -> Option<(&'static str, i64)> {
    Some(match node {
        "node_1_2" => ("gacha_pac1", 1),
        "node_1_3" => ("gacha_pac2", 1),
        "node_1_5" => ("gacha_newplayer", 1),
        "node_2_5" => ("gacha_direct", 100),
        "node_3_3" => ("gacha_pac3", 1),
        "node_3_7" => ("gacha_pac4", 1),
        "node_3_13" | "node_3_17" | "node_4_6" => ("gacha_direct", 200),
        "node_4_3" => ("gacha_pac5", 1),
        "node_4_4" => ("gacha_pac6", 1),
        _ => return None,
    })
}

fn plot_reward(node: &str) -> Option<&'static str> {
    Some(match node {
        "node_1_1" => "plot_lhruin",
        "node_1_4" => "plot_lhbot",
        "node_2_1" => "plot_lhrock",
        "node_2_2" => "plot_lhtree",
        "node_2_4" => "plot_lhhe",
        "node_3_1" => "plot_lhbat",
        "node_3_4" => "plot_lhshop",
        "node_3_5" => "plot_lhcol",
        "node_3_8" => "plot_lhdoor",
        "node_3_9" => "plot_lhvlg",
        "node_3_11" => "plot_lhnat",
        "node_3_12" => "plot_lhsht",
        "node_3_15" => "plot_lhfac",
        "node_3_16" => "plot_lhside",
        _ => return None,
    })
}
