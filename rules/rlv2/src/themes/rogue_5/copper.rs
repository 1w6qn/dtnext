mod bag;
mod command;
mod drawing;
mod nodes;
mod rewards;
pub(crate) mod exchange;
mod wrath;

use bag::{occupied_groups, random_coin};
pub(crate) use bag::{coin_instance, stock_coin};
pub(super) use bag::battle_coins;
pub use command::copper_command;
pub(crate) use command::{gild_event, offer_coin};
use drawing::{draw, draw_count, draw_event, drawable};
pub(crate) use drawing::{draw_for_transition, enter_floor};
pub(crate) use nodes::{finish_node, reroll_node};
use rewards::{coin_gained, coin_lost, CoinReceipt};
pub(crate) use rewards::{
    active_buffs, battle_drops, gain_count, grant_nonbattle_rewards, lucky_counts,
    newly_drawn_buffs,
};
pub(crate) use wrath::{gain_wrath, pacify};

use crate::runtime::pending::PendingQueue;
use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};
use crate::*;

mod divine;
mod events;
pub(crate) use events::{agent, relic_exchange};
pub(crate) use divine::{
    battle_stage as divine_battle_stage, begin as begin_divine, choice_available as divine_choice_available,
    followup as divine_followup, next_scene as divine_next_scene, project_options as divine_project_options,
    trial_failure as divine_trial_failure,
};

// 推送只读取完成后的岁时状态，不再次抽样、发放或改变钱盒。
pub(crate) fn transition_pushes(
    pkg: &Package, before: &Value, after: &Value, out: &mut Vec<Value>,
) {
    use crate::push::message;
    let old_ids = |v: &Value| v.array_items().filter_map(Value::as_str)
        .map(str::to_owned).collect::<BTreeSet<_>>();
    let a = old_ids(&before["module"]["wrath"]["wraths"]);
    let b = old_ids(&after["module"]["wrath"]["wraths"]);
    let wrath = document(pkg, "Wrath");
    let rows = wrath.as_ref().map(|r| records(r, "WrathData")).unwrap_or_default();
    for id in b.difference(&a) {
        let source = rows.get(id.as_str()).filter(|r| r.bool("IsPacified") == Some(true))
            .and_then(|row| {
                let group = row.str("Group")?;
                a.difference(&b).find(|old| rows.get(old.as_str())
                    .is_some_and(|data| data.str("Group") == Some(group)))
            });
        if let Some(cost) = source {
            out.push(message("rlv2PacifyWrath", json!({"cost":cost,"gain":id})));
        } else {
            out.push(message("rlv2GotWrath", json!({"id":id})));
        }
    }
    fn draw(v: &Value) -> Option<&Value> {
        common::pending_slice(&v["player"]).iter()
            .find(|event| event.pointer("/content/drawCopper").is_some())
    }
    let old = draw(before);
    let Some(next) = draw(after).filter(|n| Some(*n) != old) else { return };
    let result = &next["content"]["drawCopper"];
    let extra = result["hitReason"].object_entries()
        .filter(|(_, v)| v.as_i64() == Some(1)).count();
    let exchange = result["exchangeInfo"].as_array().map_or(0, Vec::len);
    for (path, count) in [("rlv2DrawCopperExtra", extra), ("rlv2DrawCopperExchange", exchange)] {
        if count > 0 { out.push(message(path, json!({"count":count}))); }
    }
    let uniform = document(pkg, "Copper")
        .and_then(|root| root.dict_record("CopperDivineData", result["divineEventId"].as_str()?))
        .and_then(|row| row.i64("ResultType"))
        .and_then(|v| pkg.enum_name("enum__Torappu_RoguelikeCopperDivineResultType", v));
    if matches!(uniform, Some("GOOD" | "BAD")) {
        if let Some(count) = result["copper"].as_array().map(Vec::len).filter(|&count| count > 0) {
            out.push(message("rlv2DrawCopperAllLuckyLevel", json!({"count":count})));
        }
    }
}

const THEME: &str = "rogue_5";
const GOLD: &str = "rogue_5_gold";
const TICKET: &str = "rogue_5_divinationkit";
const BLANK: &str = "rogue_5_copper_B_01_a";
const REDRAWS: &[&str] = &["rlv2", "run", "copperRedraws"];
const DIVINE_GROUP: &str = "rogue_5_nextlevel_1";

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum CopperCommand {
    Redraw { freeze_indexes: Vec<String> },
    ConfirmDraw,
    Change { index: String },
    Gild { choice: Option<String>, leave: bool },
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopperDraw {
    pub copper: Vec<String>,
    pub divine_event_id: String,
    pub hit_reason: BTreeMap<String, i64>,
    pub exchange_info: Vec<Value>,
}

fn records<'a>(record: &Record<'a>, field: &str) -> BTreeMap<&'a str, Record<'a>> {
    dtnext_data::record::key_values(record.list(field)).collect()
}

fn document<'a>(pkg: &'a Package, field: &str) -> Option<Record<'a>> {
    pkg.rogue_module(THEME)?.table(field)
}

fn copper_replacement<'a>(module: &Record<'a>, alias: &str) -> Option<&'a str> {
    module.list("ChangeCopperMap")?.find_by_str("Key", alias)?.nonempty_str("Value")
}

pub(crate) fn collectable_ids<'a>(module: &Record<'a>) -> BTreeSet<&'a str> {
    let aliases: BTreeSet<_> = module.records("ChangeCopperMap")
        .filter_map(|row| row.nonempty_str("Key")).collect();
    dtnext_data::record::key_values(module.list("CopperData"))
        .filter_map(|(id, _)| (!aliases.contains(id)).then_some(id))
        .collect()
}

pub(crate) fn projection() -> Value {
    json!({"bag": {}, "redrawCost": 0, "redrawFreeze": false, "redrawFreezeCnt": 0})
}

fn record_coin(state: &mut PlayerState, coin: &Record<'_>) -> RuleResult {
    let id = coin.nonempty_str("Id").or_internal("通宝缺少图鉴编号")?;
    crate::settle::note_discovery(state, "copper", id)
}

pub(super) fn archive_group<'a>(detail: &Record<'a>, archive: &Record<'a>, id: &str) -> Option<Record<'a>> {
    // 捕风的四个方向和部分升级通宝共用 GroupId，品相必须沿图鉴里的实体分组查找。
    let base = detail.dict_record("Items", id)?.nonempty_str("ItemIconGroupId")?;
    archive.dict_record("Coppers", base)
        .filter(|row| dtnext_data::record::strings(row.list("CoppersInGroup")).any(|member| member == id))
}

fn drawn(coin: &Value) -> bool {
    coin["isDrawn"].as_bool() == Some(true) || coin["isDrawn"].as_i64() == Some(1)
}

fn has_lucky_level(pkg: &Package, coin: &Record<'_>, level: &str) -> bool {
    coin.bool("IsAllLuckyLevel") == Some(true)
        || coin.i64("LuckyLevel").and_then(|value| {
            pkg.enum_name("enum__Torappu_RoguelikeCopperLuckyLevel", value)
        }) == Some(level)
}

fn held_buffs(pkg: &Package, current: &Value) -> Vec<RelicBuff> {
    content::inventory_buffs(pkg, current, THEME, true).collect()
}

fn coin_buffs(pkg: &Package, coin: &Record<'_>) -> Vec<RelicBuff> {
    vec_strings(coin, "BuffItemIdList")
        .iter()
        .filter_map(|id| relic_buffs(pkg, THEME, id))
        .flatten()
        .collect()
}
