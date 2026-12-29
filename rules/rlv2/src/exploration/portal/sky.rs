pub(crate) mod battle;
mod entry;
mod exit;
mod layout;
mod reveal;

pub(crate) use entry::{enter, entry_supported};
pub(crate) use exit::{battle_rewards, finish, leave, leave_if_exhausted, leave_trial};
use layout::{KINDS, ORIGIN, TRIAL_GATE};
pub(crate) use reveal::reveal_current_shops;

use dtnext_rules_core::prelude::*;
use crate::*;
use std::collections::{BTreeMap, BTreeSet};

const SKY_UNLOCK: i64 = 1;
const SKY_CLOSE: i64 = 3;
const ENTRY: &[&str] = &["rlv2", "run", "sky", "entry"];

fn sky_module(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_module("rogue_5")?.table("Sky")
}

fn sky_ap_item<'a>(module: &Record<'a>) -> Option<&'a str> {
    module.table("ModuleConsts")?.nonempty_str("SkyApItemId")
}

fn is_repeatable(pkg: &Package, kind: i64) -> bool {
    pkg.enum_name("enum__Torappu_RoguelikeSkyZoneNodeType", kind)
        .and_then(|id| sky_module(pkg)?.dict_record("NodeData", id))
        .filter(|row| row.i64("EvtType") == Some(kind))
        .and_then(|row| row.bool("IsRepeatedly")) == Some(true)
}

fn node_key(x: i64, y: i64) -> String {
    (x * 100 + y).to_string()
}

fn stored_ap(current: &mut Value, item_id: &str) -> i64 {
    let consumables = some_or!(current.pointer_mut("/inventory/consumable").and_then(Value::as_object_mut), return 0);
    let amount = consumables
        .get(item_id)
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    consumables.insert(item_id.to_string(), json!(0));
    amount
}

fn zone_path(zone: i64) -> String {
    format!("/module/sky/zones/{zone}")
}

pub(crate) fn is_zone(current: &Value, zone: i64) -> bool {
    current.pointer(&zone_path(zone)).is_some()
}

pub(crate) fn node_kind(current: &Value, zone: i64, index: &str) -> Option<&'static str> {
    let kind = current.pointer(&format!("{}/nodes/{index}/type", zone_path(zone)))?.as_i64()?;
    KINDS.into_iter().find(|entry| entry.value == kind).map(|entry| entry.name)
}

fn revealed(zone: &Value) -> i64 {
    zone["nodes"].as_object().map_or(0, |nodes| {
        nodes.values().filter(|node| {
            node["type"].as_i64() != Some(ORIGIN.value)
                && node["state"].i64_or_zero() != 0
        }).count() as i64
    })
}

pub(crate) fn origin_zone(state: &mut PlayerState) -> Option<i64> {
    crate::ext::ext_get(state, ENTRY)?.get("zone")?.as_i64()
}

fn zone_meta(state: &mut PlayerState, zone: i64) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "run", "sky", "maps", &zone.to_string()])
}

pub(crate) fn scene(state: &mut PlayerState, zone: i64, index: &str) -> Option<String> {
    zone_meta(state, zone)?.get("scenes")?.get(index)?.as_str().map(str::to_owned)
}

pub(crate) fn choice_condition(
    current: &Value,
    player: &Value,
    choice: &ChoiceRow,
) -> Option<bool> {
    if choice.id == "choice_ro5_heaven1_2" {
        let required = choice.description.split_once("<@ro5.get>")?.1
            .split_once("</>")?.0.parse::<usize>().ok()?;
        return Some(current["troop"]["chars"].as_object().is_some_and(|chars| {
            chars.values().filter(|ch| rogue_5_mechanics::candled(ch)).count() >= required
        }));
    }
    if !choice.id.starts_with("choice_ro5_lokk") || !choice.description.starts_with("当前") {
        return None;
    }
    let (condition, number) = choice.description.split_once("<@ro5.get>")?;
    let threshold = number.split_once("</>")?.0.parse::<i64>().ok()?;
    let resource = if condition.contains("源石锭") {
        player["property"]["gold"].i64_or_zero()
    } else if condition.contains("希望") {
        scene::available_hope(player)
    } else if condition.contains("票券") {
        current["inventory"]["consumable"]["rogue_5_divinationkit"].i64_or_zero()
    } else if condition.contains("烛火") {
        return player["cursor"]["zone"].as_i64().filter(|zone| is_zone(current, *zone))
            .map(|zone| ap(current, zone) <= threshold);
    } else if condition.contains("生命值上限") {
        player["property"]["hp"]["max"].i64_or_zero()
    } else if condition.contains("生命值") {
        player["property"]["hp"]["current"].i64_or_zero()
    } else {
        return None;
    };
    if condition.contains("大于等于") {
        Some(resource >= threshold)
    } else if condition.contains("小于等于") {
        Some(resource <= threshold)
    } else {
        Some(resource == threshold)
    }
}

pub(crate) fn trade_available(state: &mut PlayerState, choice: &str) -> bool {
    let suffix = some_or!(choice.strip_prefix("choice_ro5_marketsp_"), return true);
    if suffix == "20" {
        return crate::ext::ext_get(state, &["rlv2", "run", "sky", "marketTrades", "2"]).is_some();
    }
    crate::ext::ext_get(state, &["rlv2", "run", "sky", "marketTrades", suffix]).is_none()
}

pub(crate) fn record_trade(
    state: &mut PlayerState,
    choice: &str,
    description: &str,
) -> RuleResult {
    if let Some(suffix) = choice.strip_prefix("choice_ro5_marketsp_").filter(|_| description.starts_with("仅一次")) {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "sky", "marketTrades", suffix], 1)?;
    }
    Ok(())
}

pub(crate) fn ending_gate(state: &mut PlayerState, zone: i64, index: &str) -> bool {
    zone_meta(state, zone).as_ref()
        .and_then(|meta| meta["endingGate"].as_str()) == Some(index)
}

fn ap(current: &Value, zone: i64) -> i64 {
    current.pointer(&format!("{}/ap", zone_path(zone))).and_then(Value::as_i64).unwrap_or_default()
}

pub(crate) fn change_ap(current: &mut Value, player: &Value, amount: i64) -> RuleResult<bool> {
    let zone = some_or!(player["cursor"]["zone"].as_i64().filter(|zone| is_zone(current, *zone)), return Ok(false));
    let amount = ap(current, zone).saturating_add(amount);
    RuleError::reject_if(amount < 0, "岁兽残识烛火不足")?;
    current["module"]["sky"]["zones"][zone.to_string()]["ap"] = json!(amount);
    Ok(true)
}

pub(crate) fn visit(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    zone: i64,
    index: &str,
    can_retry: bool,
) -> RuleResult {
    if !is_zone(current, zone) {
        return Ok(());
    }
    let path = format!("{}/nodes/{index}", zone_path(zone));
    let node = current.pointer(&path).or_bad_request("岁兽残识节点不存在")?;
    let kind = node["type"].i64_or_zero();
    RuleError::reject_if(node["state"].as_i64() != Some(SKY_UNLOCK) || kind == ORIGIN.value, "岁兽残识节点当前不可进入")?;
    let player = current["player"].clone();
    let position = &player["cursor"]["position"];
    let same = matches!((position["x"].as_i64(), position["y"].as_i64()), (Some(x), Some(y)) if node_key(x, y) == index);
    RuleError::reject_if(same && !(can_retry || is_repeatable(pkg, kind)), "已经在该节点")?;
    RuleError::reject_if(ap(current, zone) <= 0, "岁兽残识烛火不足")?;
    if kind == TRIAL_GATE.value {
        crate::ext::ext_set(state, &["rlv2", "run", "sky", "trialFrom"], position.clone())?;
    } else if !(can_retry && same) {
        change_ap(current, &player, -1)?;
        crate::training::spent(state, current, "spZoneSteps", 1)?;
    }
    if let Some(kind) = KINDS.into_iter().find(|entry| entry.value == kind) {
        run_counter_add(state, &["visitedSkyNodeTypes", kind.name], 1);
    }
    Ok(())
}
