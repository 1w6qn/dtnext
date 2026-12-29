use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::rlv2::*;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::rlv2::runtime::pending::PendingQueue;

const THEME: &str = "rogue_6";
const EXCHANGE: &[&str] = &["rlv2", "run", "relicExchange"];

fn choice_number(choice: &str) -> Option<(&str, u8)> {
    let (family, number) = choice.strip_prefix("choice_")?.rsplit_once('_')?;
    if !matches!(family, "ro6_sacrifice1" | "ro6_sacrifice2") {
        return None;
    }
    Some((family, number.parse().ok()?))
}

fn has_second_exchange(state: &mut PlayerState, pkg: &Package) -> bool {
    native_growth::run(state, pkg, THEME, Growth::ExchangeExtra) > 0
}

pub(in crate::rlv2) fn finish_after_reward(state: &mut PlayerState, pkg: &Package, choice: &str) -> bool {
    match choice_number(choice) {
        Some((_, 2..=4)) => !has_second_exchange(state, pkg),
        Some((_, 7..=9)) => true,
        _ => false,
    }
}

fn exchange_node(current: &Value) -> Option<String> {
    let CursorNode { index, node, .. } = cursor_node(current)?;
    (current["game"]["theme"].as_str() == Some(THEME)
        && current["player"]["state"].as_str() == Some("PENDING")
        && node["type"].as_i64() == Some(EV_SACRIFICE))
    .then_some(index)
}

pub(in crate::rlv2) fn is_relic(event: &Value) -> bool {
    let ty = &event["content"]["sacrifice"]["type"];
    ty.as_i64() == Some(0) || ty.as_str() == Some("RELIC")
}

fn has_exchangeable_relic(detail: &Record<'_>, current: &Value) -> bool {
    rogue_6_relics::instances(current)
        .filter_map(|(_, item)| item["id"].as_str())
        .any(|id| common::sacrifice_rarity(detail, id, 9).is_some())
}

pub(in crate::rlv2) fn choice_available(detail: &Record<'_>, current: &Value, choice: &str) -> Option<bool> {
    matches!(choice_number(choice), Some((_, 1 | 6))).then(|| has_exchangeable_relic(detail, current))
}

pub(in crate::rlv2::rogue_6) fn show_scrap_exchange(state: &mut PlayerState, pkg: &Package, current: &Value, choice: &str) -> bool {
    !matches!(choice_number(choice), Some((_, 11 | 14)))
        || (native_growth::run(state, pkg, THEME, Growth::ScrapExchange) > 0
            && current["module"]["scrap"]["inventory"].as_object().is_some_and(|items| !items.is_empty()))
}

pub(in crate::rlv2) fn enqueue(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    origin: &Value,
    choice: &str,
) -> RuleResult<Value> {
    let node = exchange_node(current).or_bad_request("当前不在失与得")?;
    let scene = match choice_number(choice) {
        Some((family, 1)) => format!("scene_{family}_enter"),
        Some((family, 6)) if has_second_exchange(state, pkg) => format!("scene_{family}_1"),
        _ => return Err(RuleError::bad_request("当前不能选择该收藏品交换")),
    };
    if origin["type"].as_str() != Some("SCENE")
        || origin["content"]["scene"]["id"].as_str() != Some(scene.as_str())
    {
        return Err(RuleError::bad_request("收藏品交换选项与当前场景不符"));
    }
    if !has_exchangeable_relic(detail, current) {
        return Err(RuleError::bad_request("没有可以交换的收藏品"));
    }
    let event = common::sacrifice_event(state, false, Some(choice))?;
    // 「上一步」恢复原场景，包括已投影的三结局选项。
    ext_set(state, EXCHANGE, json!({
        "index":event["index"], "node":node, "cursor":current["player"]["cursor"],
        "origin":origin, "choice":choice,
    }))?;
    Ok(event)
}

pub(in crate::rlv2) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    pending_index: usize,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let node = exchange_node(current).or_bad_request("当前不在失与得")?;
    let mut player = current["player"].clone();
    let mut pending = PendingQueue::take(&mut player);
    let event = pending.front().filter(|_| pending_index == 0).or_bad_request("当前收藏品交换尚不可处理")?;
    let event_id = event["index"].as_str().or_internal("收藏品交换事件缺少编号")?;
    let context = ext_get(state, EXCHANGE)
        .filter(|ctx| {
            ctx["index"].as_str() == Some(event_id)
                && ctx["node"].as_str() == Some(node.as_str())
                && ctx["cursor"] == current["player"]["cursor"]
        }).or_bad_request("收藏品交换事件不属于当前节点")?;
    let (family, turn) = context["choice"].as_str().and_then(choice_number)
        .filter(|(_, number)| matches!(*number, 1 | 6)).or_bad_request("收藏品交换的来源选项无效")?;
    let next = if leave {
        context["origin"].clone()
    } else {
        let instance = choice.filter(|id| !id.is_empty()).or_bad_request("未选择要交换的收藏品")?;
        let held = current.pointer("/inventory/relic").and_then(|r| r.get(instance))
            .and_then(|r| r["id"].as_str()).or_bad_request("待交换收藏品实例不存在")?;
        let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
        let tier = common::sacrifice_rarity(&detail, held, 9).or_bad_request("该收藏品不可交换")?;
        let mut rng = super::reward_pools::rng(state, current, &format!("exchange|{event_id}|{instance}"));
        let reward = super::reward_pools::draw_relic(state, &detail, current, Some(tier), &mut rng)?;
        let reward = rogue_6_difficulty::relic_variant(pkg, current, &reward).unwrap_or(&reward);
        let scene = format!("scene_{family}_{}", if turn == 1 { tier } else { tier + 4 });
        let option = format!("choice_{family}_{}", if turn == 1 { tier } else { tier + 5 });
        detail.dict_record("ChoiceScenes", &scene).or_internal("缺少收藏品交换结果幕")?;
        detail.dict_record("Choices", &option).or_internal("缺少领取交换收藏品的选项")?;
        let seq = next_event_index(state)?;
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", instance])?;
        common::pending_event("SCENE", seq, json!({"scene":{
            "id":scene, "choices":{(&option):1},
            "choiceAdditional":{(&option):{"rewards":[{"id":reward,"type":"ITEM","count":1}]}},
            "independent":false,
        }}))
    };
    ext_remove(state, EXCHANGE)?;
    if pending.as_slice().get(1).is_some_and(|scene| {
        scene["type"].as_str() == Some("SCENE") && scene["index"] == context["origin"]["index"]
    }) {
        pending.remove_at(1);
    }
    pending.replace_at(0, next);
    pending.resume(&mut player);
    state.save_part("player", player)?;
    Ok(Vec::new())
}
