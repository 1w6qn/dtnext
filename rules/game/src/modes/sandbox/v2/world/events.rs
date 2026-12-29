mod choices;
mod expeditions;
mod items;
mod quests;

use choices::Selection;
pub(super) use items::can_award_pig;
pub(in super::super) use choices::choose;
pub(in crate::modes::sandbox::v2) use expeditions::settle_expeditions;
pub(in super::super) use expeditions::start_mission;
pub(super) use expeditions::advance;
pub(in super::super) use quests::battle_story;
pub(super) use quests::{begin_quest, complete_quest, quest_badge, spawn_npc};

use crate::modes::sandbox::ConfigValue;
use super::{
    ensure_active, flag, list, number, record_ap, rift_dialogue, roll, story, unlock_node, Context,
};
pub(super) use crate::sandbox_v2::array_mut;
use crate::sandbox_v2::battle;
use crate::sandbox_v2::economy;
use anyhow::{anyhow, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn spawn(
    game: &mut Value,
    data: &Value,
    node_id: &str,
    event_id: &str,
    source: Value,
    badge: i64,
) -> Result<()> {
    let scene = data["eventData"][event_id]["enterSceneId"]
        .as_str()
        .context("unknown sandbox event")?;
    let next_inst = game["event"]["node"].object_entries()
        .flat_map(|(_, items)| list(items))
        .map(|row| number(&row["instId"]))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let rows = array_mut(&mut game["event"]["node"][node_id]);
    if !rows.iter().any(|row| row["id"].as_str() == Some(event_id)) {
        rows.push(json!({"instId":next_inst,"id":event_id,"scene":scene,"state":0,"badge":badge,"src":source}));
    }
    Ok(())
}

pub(super) fn refresh_rift_offers(ctx: &mut Context<'_>) -> Result<()> {
    if ctx.topic != "sandbox_1" || !ctx.ordinary_mode() {
        return Ok(());
    }
    // PRTS 沙洲遗闻/陌域的五处接取地点，节点映射取主地图的相同区域和关卡。
    const FIXED_LOCATIONS: &[&[&str]] = &[
        &["n0FB8", "n4121", "nAB04"],
        &["n71D1", "nF294"],
        &["n2D0A"],
        &["nCC82"],
        &["n7A2B"],
    ];
    let completed = ctx.save["riftInfo"]["fixFinish"].clone();
    let next = FIXED_LOCATIONS.iter().enumerate().find(|(i, _)| {
        let id = format!("fixed_dungeon_{}", i + 1);
        !list(&completed).iter().any(|row| row.as_str() == Some(&id))
    });
    if let Some(nodes) = ctx.save["main"]["npc"]["node"].as_object_mut() {
        for npcs in nodes.values_mut().filter_map(Value::as_array_mut) {
            npcs.retain(|npc| {
                let Some(index) = npc["id"]
                    .as_str()
                    .and_then(|id| id.strip_prefix("npc_rift_mscskt_"))
                else {
                    return true;
                };
                let rift = format!("fixed_dungeon_{index}");
                !list(&completed)
                    .iter()
                    .any(|done| done.as_str() == Some(&rift))
            });
        }
        nodes.retain(|_, entries| !list(entries).is_empty());
    }
    if let Some((index, locations)) = next {
        let available = locations
            .iter()
            .any(|node| number(&ctx.save["main"]["map"]["node"][*node]["state"]) > 0);
        if available {
            ctx.save["riftInfo"]["isUnlocked"] = json!(true);
            let npc = format!("npc_rift_mscskt_{}", index + 1);
            let quest = format!("rift_fixed_{}", index + 1);
            for node in *locations {
                if number(&ctx.save["main"]["map"]["node"][*node]["state"]) > 0 {
                    spawn_npc(ctx, node, &npc, 1, &quest)?;
                }
            }
        }
    } else if let Some(market) = rift_dialogue::market(ctx).map(str::to_owned) {
        if rift_dialogue::fixed_cleared(ctx) {
            spawn_npc(ctx, &market, "npc_rift_mailbox", 2, "")?;
        }
    }
    if flag(&ctx.save["challenge"]["hasSettleDayDoc"]) {
        if let Some(market) = rift_dialogue::market(ctx).map(str::to_owned) {
            spawn_npc(ctx, &market, "npc_rift_xbamai", 2, "")?;
        }
    }
    Ok(())
}

fn remove_event(ctx: &mut Context<'_>, sel: &Selection<'_>) {
    let nodes = &mut ctx.save[sel.dungeon]["event"]["node"];
    let rows = array_mut(&mut nodes[sel.node]);
    rows.remove(sel.index);
    if rows.is_empty() {
        if let Some(node_map) = nodes.as_object_mut() {
            node_map.remove(sel.node);
        }
    }
}

fn spend_ap(ctx: &mut Context<'_>, dungeon: &str, cost: i64) -> Result<()> {
    let balance = number(&ctx.save[dungeon]["game"]["ap"]);
    ensure!(
        cost >= 0 && balance >= cost,
        "sandbox decisions are exhausted"
    );
    ctx.save[dungeon]["game"]["ap"] = json!(balance - cost);
    record_ap(ctx, dungeon, cost);
    Ok(())
}

fn text<'a, I: serde_json::value::Index>(value: &'a Value, key: I) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow!("missing sandbox event identifier"))
}
