//! 黑流树海「失与得」的收藏品分支；零件和结局选项各自结算。

use super::super::*;
use crate::ext::{ext_get, ext_remove, ext_set};

const THEME: &str = "rogue_6";
const EXCHANGE: &[&str] = &["rlv2", "run", "relicExchange"];

fn choice_number(choice: &str) -> Option<(&str, u8)> {
    let (family, number) = choice.strip_prefix("choice_")?.rsplit_once('_')?;
    if !matches!(family, "ro6_sacrifice1" | "ro6_sacrifice2") {
        return None;
    }
    Some((family, number.parse().ok()?))
}

fn has_second_exchange(state: &mut PlayerState) -> bool {
    let unlocked = development::run_unlocked(state);
    buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_32")
}

pub(in crate::rlv2) fn finish_after_reward(state: &mut PlayerState, choice: &str) -> bool {
    match choice_number(choice) {
        Some((_, 2..=4)) => !has_second_exchange(state),
        Some((_, 7..=9)) => true,
        _ => false,
    }
}

fn exchange_node(current: &Value) -> Option<String> {
    let (_, index, _, _, _, node) = cursor_node_with_index(current)?;
    (current["game"]["theme"].as_str() == Some(THEME)
        && current["player"]["state"].as_str() == Some("PENDING")
        && node["type"].as_i64() == Some(EV_SACRIFICE))
    .then_some(index)
}

fn input_rarity(detail: &Record<'_>, id: &str) -> Option<i64> {
    let item = scrap::row(detail, "Items", id)?;
    if item.i64("Type") != Some(9) || item.bool("CanSacrifice") != Some(true) {
        return None;
    }
    item.i64("Rarity").filter(|rarity| matches!(*rarity, 2..=4))
}

pub(in crate::rlv2) fn is_relic(event: &Value) -> bool {
    let ty = &event["content"]["sacrifice"]["type"];
    ty.as_i64() == Some(0) || ty.as_str() == Some("RELIC")
}

pub(in crate::rlv2) fn enqueue(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    origin: &Value,
    choice: &str,
) -> Result<Value, RuleError> {
    let node = exchange_node(current).ok_or_else(|| RuleError::bad_request("当前不在失与得"))?;
    let scene = match choice_number(choice) {
        Some((family, 1)) => format!("scene_{family}_enter"),
        Some((family, 6)) if has_second_exchange(state) => format!("scene_{family}_1"),
        _ => return Err(RuleError::bad_request("当前不能选择该收藏品交换")),
    };
    if origin["type"].as_str() != Some("SCENE")
        || origin.pointer("/content/scene/id").and_then(Value::as_str) != Some(scene.as_str())
    {
        return Err(RuleError::bad_request("收藏品交换选项与当前场景不符"));
    }
    if !blackstream_relics::instances(current)
        .filter_map(|(_, item)| item["id"].as_str())
        .any(|id| input_rarity(detail, id).is_some())
    {
        return Err(RuleError::bad_request("没有可以交换的收藏品"));
    }
    let seq = next_event_index(state)?;
    let index = format!("e_{seq}");
    // 「上一步」恢复原场景，包括已投影的三结局选项。
    ext_set(
        state,
        EXCHANGE,
        json!({
            "index": index,
            "node": node,
            "cursor": current["player"]["cursor"],
            "origin": origin,
            "choice": choice,
        }),
    )?;
    Ok(json!({
        "index": index,
        "type": "SACRIFICE",
        "content": {"sacrifice": {"type": 0, "priceId": "", "cost": 0, "_choiceId": choice}},
    }))
}

pub(in crate::rlv2) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    pending_index: usize,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<Vec<Value>, RuleError> {
    let node = exchange_node(current).ok_or_else(|| RuleError::bad_request("当前不在失与得"))?;
    let mut player = current["player"].clone();
    let pending = player["pending"]
        .as_array_mut()
        .filter(|_| pending_index == 0)
        .ok_or_else(|| RuleError::bad_request("当前收藏品交换尚不可处理"))?;
    let event = &pending[pending_index];
    let event_id = event["index"]
        .as_str()
        .ok_or_else(|| RuleError::internal("收藏品交换事件缺少编号"))?;
    let context = ext_get(state, EXCHANGE)
        .filter(|ctx| {
            ctx["index"].as_str() == Some(event_id)
                && ctx["node"].as_str() == Some(node.as_str())
                && ctx["cursor"] == current["player"]["cursor"]
        })
        .ok_or_else(|| RuleError::bad_request("收藏品交换事件不属于当前节点"))?;
    let source = context["choice"]
        .as_str()
        .and_then(choice_number)
        .filter(|(_, number)| matches!(*number, 1 | 6))
        .ok_or_else(|| RuleError::bad_request("收藏品交换的来源选项无效"))?;
    let mut consumed = None;
    let next = if leave {
        context["origin"].clone()
    } else {
        let instance = choice
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("未选择要交换的收藏品"))?;
        let held = current
            .pointer("/inventory/relic")
            .and_then(|relics| relics.get(instance))
            .and_then(|row| row["id"].as_str())
            .ok_or_else(|| RuleError::bad_request("待交换收藏品实例不存在"))?;
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        let (pool, rarity) = match input_rarity(&detail, held) {
            Some(2) => ("node_sacrifice_normal_relic_output", 0),
            Some(3) => ("node_sacrifice_rare_relic_output", 1),
            Some(4) => ("node_sacrifice_super_rare_relic_output", 2),
            _ => return Err(RuleError::bad_request("该收藏品不可交换")),
        };
        // 用扣除前的库存抽取，避免把刚交出的藏品（或它的难度变体）原样抽回。
        let reward = blackstream_relics::draw(
            state,
            &detail,
            current,
            pool,
            now,
            &format!("sacrifice-relic|{event_id}|{instance}"),
            1,
        )
        .into_iter()
        .next()
        .ok_or_else(|| RuleError::bad_request("该收藏品的交换池没有可用奖励"))?;
        let variant = blackstream_difficulty::relic_variant(
            pkg,
            current,
            blackstream_relics::base_id(&reward),
        )
        .unwrap_or(&reward);
        if scrap::row(&detail, "Items", &reward).and_then(|item| item.i64("Type")) != Some(9)
            || relic_buffs(pkg, THEME, variant).is_none()
        {
            return Err(RuleError::internal("收藏品交换奖励缺少定义"));
        }
        let (family, round) = source;
        // 按 2.7.91 内容包的三组结果幕推定 N/R/SR 的编号顺序；未取得官服场景回包。
        let (scene, accept) = if round == 1 { (2, 2) } else { (6, 7) };
        let scene_id = format!("scene_{family}_{}", scene + rarity);
        let accept = format!("choice_{family}_{}", accept + rarity);
        let seq = next_event_index(state)?;
        consumed = Some(instance);
        json!({
            "index": format!("e_{seq}"),
            "type": "SCENE",
            "content": {"scene": {
                "id": scene_id,
                "choices": {(accept.as_str()): 1},
                "choiceAdditional": {(accept.as_str()): {"rewards": [{"id": reward, "type": "ITEM", "count": 1}]}},
                "independent": false,
            }},
        })
    };
    if let Some(instance) = consumed {
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", instance])?;
    }
    ext_remove(state, EXCHANGE)?;
    if pending.get(pending_index + 1).is_some_and(|scene| {
        scene["type"].as_str() == Some("SCENE") && scene["index"] == context["origin"]["index"]
    }) {
        pending.remove(pending_index + 1);
    }
    pending[pending_index] = next;
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(Vec::new())
}
