mod identification;
mod legacy;
mod movement;
mod pool;
mod trade;
mod valuation;

pub use identification::{scrap_identify, ScrapIdentifyOutcome};
use legacy::positive_valuation;
pub use legacy::scrap_sacrifice_choice;
pub(crate) use legacy::{apply_band, apply_legacy_choices, legacy_mode_gifts};
pub(crate) use pool::{candidates, initialise, random_id, shop_candidates};
pub(super) use pool::ordinary_drop;
use trade::first_instance;
pub use trade::scrap_discard;
pub(crate) use trade::{consume_by_kind, consume_named, sale_refreshes_shop, sell};
use valuation::add_value;
pub(crate) use valuation::{
    apply_leak_penalty, appreciate_natural, on_battle, on_new_floor, on_recruit, removal_delta,
};
pub(super) use valuation::on_nodes_revealed;

use crate::development::effects::{self as native_growth, Effect as Growth};
use crate::event_kind::SECRET_SHOP;
use crate::runtime::pending::PendingQueue;
use dtnext_rules_core::prelude::*;
use crate::*;
use std::collections::BTreeSet;

pub(crate) use movement::movement_effects;

const THEME: &str = "rogue_6";
const SCRAP_PATH: &[&str] = &["rlv2", "current", "module", "scrap"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Move,
    Goods,
    Passive,
}

pub(crate) fn module_definition(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_module(THEME)?.table("Scrap")
}

fn entry<'a>(data: &Record<'a>, list: &str, id: &str) -> Option<Record<'a>> {
    data.list(list)?.find_by_str("Key", id)
}

fn kind_from_entry(row: Record<'_>) -> Option<Kind> {
    match row.i64("Value")? {
        1 => Some(Kind::Move),
        2 => Some(Kind::Goods),
        3 => Some(Kind::Passive),
        _ => None,
    }
}

pub(crate) fn kind(pkg: &Package, id: &str) -> Option<Kind> {
    kind_from_entry(entry(&module_definition(pkg)?, "ScrapItemToType", id)?)
}

pub(crate) fn move_definition<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    module_definition(pkg)?.dict_record("MoveScrapData", id)
}

pub(crate) fn seed_id(pkg: &Package) -> Option<&str> {
    module_definition(pkg)?
        .table("ModuleConsts")?
        .str("IdentifyScrapId")
}

fn read_scrap(current: &Value) -> Option<&Value> {
    current
        .pointer("/module/scrap")
        .filter(|value| value.is_object())
}

fn scrap_mut(current: &mut Value) -> RuleResult<&mut Value> {
    current
        .pointer_mut("/module/scrap").filter(|value| value.is_object()).or_bad_request("当前探索没有零件箱")
}

fn inventory(current: &Value) -> Option<&Map<String, Value>> {
    read_scrap(current)?.get("inventory")?.as_object()
}

fn inventory_mut(current: &mut Value) -> RuleResult<Option<&mut Map<String, Value>>> {
    Ok(scrap_mut(current)?
        .get_mut("inventory")
        .and_then(Value::as_object_mut))
}

pub(crate) fn has_instance(current: &Value, id: &str) -> bool {
    inventory(current).is_some_and(|rows| {
        rows.values()
            .any(|v| v.field_str("id") == Some(id))
    })
}

pub(crate) fn count_by_prefix(current: &Value, prefix: &str) -> i64 {
    inventory(current)
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter(|v| {
            v.field_str("id")
                .is_some_and(|id| id.starts_with(prefix))
        })
        .count() as i64
}

fn broke(id: &str) -> Value {
    push::message("rlv2ScrapBreak", json!({"idList":[id]}))
}

fn vehicle_change() -> Value {
    push::empty("rlv2VehicleChange")
}

fn base_value(data: &Record<'_>, id: &str, kind: Kind) -> RuleResult<i64> {
    let table = match kind {
        Kind::Move => "MoveScrapData",
        Kind::Goods => "GoodsScrapData",
        Kind::Passive => "PassiveScrapData",
    };
    data.dict_record(table, id).or_internal("零件定义缺失")?.require_i64("SellPrice")
}

fn relic_ids(current: &Value) -> impl Iterator<Item = &str> {
    current["inventory"]["relic"].as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(|v| v.get("id")?.as_str())
}

fn effective_buffs(pkg: &Package, current: &Value, key: &str) -> Vec<RelicBuff> {
    let mut ids: BTreeSet<_> = relic_ids(current).collect();
    if let Some(id) = current["game"]["relic"]["id"].as_str() {
        ids.insert(id);
    }
    ids.into_iter()
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .filter(|buff| buff.key == key)
        .collect()
}

pub(crate) fn has_relic_buff(pkg: &Package, current: &Value, key: &str) -> bool {
    !effective_buffs(pkg, current, key).is_empty()
}

pub(crate) fn adjust_limit(current: &mut Value, delta: i64) -> RuleResult<Vec<Value>> {
    let scrap = scrap_mut(current)?;
    let before = scrap.field_i64("limit").unwrap_or(10);
    let after = before.saturating_add(delta).max(0);
    if before == after {
        return Ok(Vec::new());
    }
    scrap["limit"] = json!(after);
    // Fragment weight toasts belong to RL04; RL06 reads the capacity from delta.
    Ok((after < before && overloaded(current))
        .then(push::scrap_limit)
        .into_iter()
        .collect())
}

pub(crate) fn overloaded(current: &Value) -> bool {
    read_scrap(current).is_some_and(|scrap| {
        let limit = scrap.field_i64("limit")
            .unwrap_or(10)
            .max(0);
        scrap.field_object("inventory")
            .is_some_and(|items| items.len() as i64 > limit)
    })
}

pub(crate) fn gain(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let definition =
        module_definition(pkg).or_internal("黑流树海零件定义缺失")?;
    let kind = kind(pkg, id).or_bad_request("未知零件")?;
    let mut pushes = Vec::new();
    let bonus = if id == "rogue_6_scrap_G_07" { 3 } else { 0 };
    for next in std::iter::once(id).chain(std::iter::repeat_n("rogue_6_scrap_G_08", bonus)) {
        let candidate_kind = if next == id { kind } else { Kind::Goods };
        let items = inventory_mut(current)?.or_internal("零件箱实例表缺失")?;
        let seq_path = ["rlv2", "run", "scrapSeq"];
        let mut slot = crate::ext::ext_get_i64(state, &seq_path)
            .unwrap_or(1)
            .max(1);
        // 现有实例给出下界，已删除的编号由局内序号保留。
        for key in items.keys() {
            if let Some(n) = key.strip_prefix("s_").and_then(|n| n.parse::<i64>().ok()) {
                slot = slot.max(n.saturating_add(1));
            }
        }
        let inst = format!("s_{slot}");
        RuleError::internal_if(items.contains_key(&inst), "零件实例编号已耗尽")?;
        let value = base_value(&definition, next, candidate_kind)?;
        items.insert(
            inst.clone(),
            json!({"instId":inst,"id":next,"value":value,"useCnt":0,"ts":now}),
        );
        for item in items.values_mut() {
            let delta = match item.field_str("id") {
                Some("rogue_6_scrap_G_07") => 1,
                Some("rogue_6_scrap_G_09") => 4,
                _ => continue,
            };
            add_value(item, delta);
        }
        crate::ext::ext_set_i64(
            state,
            &seq_path,
            slot.checked_add(1).or_internal("零件实例编号已耗尽")?,
        )?;
        crate::settle::note_discovery(state, "scrap", next)?;
        count_exploration_item(state, 1);
        pushes.push(push::message("rlv2GotRandScrap", json!({"idList":[next]})));
    }
    crate::training::scraps_gained(state, current, pushes.len() as i64)?;
    if overloaded(current) {
        pushes.push(push::scrap_limit());
    }
    Ok(pushes)
}

fn remove(current: &mut Value, inst: &str) -> RuleResult<(Value, bool)> {
    let scrap = scrap_mut(current)?;
    let active = scrap["activeVehicle"]["instId"].as_str()
        == Some(inst);
    let item = scrap
        .get_mut("inventory")
        .and_then(Value::as_object_mut)
        .and_then(|items| items.remove(inst)).or_bad_request("零件实例不存在")?;
    if active {
        scrap["activeVehicle"] = json!({"isWalk":true});
    }
    Ok((item, active))
}

pub(crate) fn save(state: &mut PlayerState, current: &Value) -> RuleResult {
    removal_delta(state, current)?;
    state.set_value(
        SCRAP_PATH,
        read_scrap(current).cloned().or_internal("零件箱缺失")?,
    )?;
    Ok(())
}

fn live(state: &mut PlayerState) -> RuleResult<Value> {
    let current = state.get(&["rlv2", "current"]).or_bad_request("没有进行中的探索")?;
    if current["game"]["theme"].as_str() != Some(THEME)
        || read_scrap(&current).is_none()
    {
        return Err(RuleError::bad_request("该操作仅适用于黑流树海"));
    }
    let status = current["player"]["state"].as_str();
    let blocked = current["player"]["pending"].as_array()
        .is_some_and(|p| {
            p.iter().any(|v| {
                matches!(
                    v.get("type").and_then(Value::as_str),
                    Some("BATTLE" | "GAME_SETTLE")
                )
            })
        });
    RuleError::reject_if(!matches!(status, Some("WAIT_MOVE" | "PENDING")) || blocked, "当前不能整理零件箱")?;
    Ok(current)
}

pub fn scrap_change_vehicle(
    state: &mut PlayerState,
    pkg: &Package,
    inst_id: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let mut current = live(state)?;
    let target = if let Some(inst) = inst_id {
        let item = inventory(&current).and_then(|items| items.get(inst)).or_bad_request("零件实例不存在")?;
        let def = item.field_str("id")
            .and_then(|id| move_definition(pkg, id)).or_bad_request("只有加工品可以搭载")?;
        let used = item.field_i64("useCnt").unwrap_or(0);
        RuleError::reject_if(used < 0 || used >= def.require_i64("Count")?, "加工品已耗尽")?;
        json!({"instId":inst,"isWalk":false})
    } else {
        json!({"isWalk":true})
    };
    let scrap = scrap_mut(&mut current)?;
    if scrap.get("activeVehicle") == Some(&target) {
        return Ok(Vec::new());
    }
    scrap["activeVehicle"] = target;
    save(state, &current)?;
    Ok(vec![vehicle_change()])
}
