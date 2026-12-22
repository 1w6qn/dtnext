mod construct;
mod daily;

use super::{
    array_mut, contains, members, number, push_unique, spend_items, string, values, Context,
};
use anyhow::{bail, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;

pub(in crate::game_modes::sandbox_v2) use construct::{construct, refresh_building_runes};
pub(in crate::game_modes::sandbox_v2) use daily::{daily_production, settle_supply, shop_buy};

fn level_config(data: &Value, level: i64) -> Option<&Value> {
    values(&data["baseUpdate"]).find(|row| row["baseLevel"].as_i64() == Some(level))
}

fn livestock<'a>(data: &'a Value, item: &str) -> Result<(&'a str, &'a Value)> {
    members(&data["livestockProduceData"])
        .find(|(_, row)| row["livestockItemId"] == item || row["shinyLivestockItemId"] == item)
        .map(|(id, row)| (id.as_str(), row))
        .with_context(|| format!("unknown sandbox V2 livestock {item}"))
}

pub(in crate::game_modes::sandbox_v2) fn sync_unlocks(ctx: &mut Context<'_>) {
    let level = number(&ctx.save["base"]["baseLv"]);
    for (id, row) in members(&ctx.data["craftItemData"]) {
        if row["isHidden"].as_bool() == Some(true) || ctx.save["build"]["book"][id].is_number() {
            continue;
        }
        let description = row["buildingUnlockDesc"].str_or_empty();
        let required = description
            .strip_prefix("驻扎地升至")
            .and_then(|text| text.split_once('级'))
            .and_then(|(level, _)| level.parse::<i64>().ok());
        if description == "初始解锁" || required.is_some_and(|required| level >= required) {
            ctx.save["build"]["book"][id] = json!(0);
        }
    }
    if let Some(row) = level_config(ctx.data, level) {
        ctx.save["supply"]["slotCnt"] = row["entryCount"].clone();
    }
    let racing = &ctx.save["racing"];
    if racing["unlock"].as_bool() == Some(true)
        && racing["bagTmp"]["cap"].as_i64().is_some_and(|limit| limit > 0)
    {
        let capacity = ctx.mode.racing.and_then(|rule| rule.rearing_capacity(level))
            .filter(|&capacity| racing["bag"]["cap"].as_i64().is_some_and(|limit| (1..capacity).contains(&limit)));
        if let Some(capacity) = capacity {
            ctx.save["racing"]["bag"]["cap"] = json!(capacity);
        }
    }
    let basic = &ctx.data["basicConst"];
    let game = &ctx.data["gameConst"];
    ctx.save["supply"]["unlock"] = json!(level >= number(&basic["logisticsUnlockLevel"]));
    ctx.save["base"]["portableUnlock"] =
        json!(level >= number(&game["portableConstructUnlockLevel"]));
    ctx.save["base"]["outpostUnlock"] =
        json!(level >= number(&game["outpostConstructUnlockLevel"]));
    if level >= 2 && ctx.save["shop"]["unlock"].as_bool() != Some(true) {
        ctx.save["shop"]["unlock"] = json!(true);
        daily::refresh_shop(ctx);
    }
    construct::refresh_alchemy(ctx);
}

pub(in super::super) fn upgrade(ctx: &mut Context<'_>) -> Result<Value> {
    ensure!(
        ctx.save["status"]["isRift"].as_bool() != Some(true),
        "cannot upgrade the main sandbox V2 base in a rift"
    );
    let level = number(&ctx.save["base"]["baseLv"]) + 1;
    let next = level_config(ctx.data, level).context("sandbox V2 base level is capped")?;
    ensure!(
        upgrade_progress(ctx, next)?
            .iter()
            .all(|[current, required]| current >= required),
        "sandbox V2 base upgrade conditions are incomplete"
    );
    let costs = super::material_costs(&next["items"], 1)?;
    spend_items(ctx, &costs)?;
    ctx.save["base"]["baseLv"] = json!(level);
    set_trap_limits(ctx, level);
    sync_unlocks(ctx);
    refresh_upgrade_progress(ctx)?;
    for (id, threshold) in [("achieve_2_1", 3), ("achieve_2_2", 6), ("achieve_2_20", 7)] {
        super::achievement::record(ctx, id, level, threshold);
    }
    Ok(json!({}))
}

pub(in crate::game_modes::sandbox_v2) fn refresh_upgrade_progress(ctx: &mut Context<'_>) -> Result<()> {
    let level = number(&ctx.save["base"]["baseLv"]);
    let progress = level_config(ctx.data, level + 1)
        .map(|row| upgrade_progress(ctx, row))
        .transpose()?
        .unwrap_or_default();
    ctx.save["base"]["upgradeProgress"] = json!(progress);
    Ok(())
}

fn upgrade_progress(ctx: &Context<'_>, next: &Value) -> Result<Vec<[i64; 2]>> {
    let mut progress = Vec::new();
    for cond in values(&next["conditions"]) {
        let required = cond["param"][0]
            .as_str()
            .context("sandbox V2 base condition has no threshold")?
            .parse::<i64>()?;
        let current = match string(cond, "limitCond")? {
            "DayCross" => number(&ctx.save["main"]["game"]["day"]).saturating_sub(1),
            "HomeBuildingHas" => {
                let id = cond["param"][1]
                    .as_str()
                    .context("sandbox V2 base condition has no building")?;
                values(&home_stage(ctx)["building"])
                    .filter(|building| {
                        let placed = some_or!(building["key"].as_str(), return false);
                        number(&building["hpRatio"]) > 0
                            && (placed == id
                                || ctx.data["itemTrapData"][placed]["minLevelItemId"].as_str()
                                    == Some(id))
                    })
                    .count() as i64
            }
            "RacingCatch" => number(&ctx.private["racingCatch"]).max(
                ["bag", "bagTmp"]
                    .iter()
                    .map(|bag| members(&ctx.save["racing"][*bag]["racer"]).count() as i64)
                    .sum(),
            ),
            "PassHuntRiftLevel" => {
                let required_level = cond["param"][1]
                    .as_str()
                    .context("sandbox V2 rift condition has no level")?
                    .parse::<i64>()?;
                let hunt = string(&ctx.data["riftConst"], "huntDungeonId")?;
                i64::from(number(&ctx.save["riftInfo"]["difficultyLvMax"][hunt]) >= required_level)
            }
            _ => bail!("unknown sandbox V2 base upgrade condition"),
        };
        progress.push([current.min(required), required]);
    }
    Ok(progress)
}

fn set_trap_limits(ctx: &mut Context<'_>, level: i64) {
    // The expansion's structure caps are per trap family; upgraded facilities share the same trap.
    for (trap, caps) in [
        ("trap_456_xbfarmm", [2, 4, 8, 12, 12, 12, 12, 12]),
        ("trap_427_xbprsh", [1, 1, 1, 2, 3, 3, 3, 3]),
        ("trap_428_xblrsh", [1, 1, 1, 2, 3, 3, 3, 3]),
        ("trap_443_xbtent", [0, 0, 0, 0, 4, 4, 4, 4]),
        ("trap_445_xbfence", [0, 0, 0, 30, 30, 30, 30, 30]),
        ("trap_487_xblfen", [0, 0, 0, 12, 12, 12, 12, 12]),
        ("trap_462_xbsighta", [0, 0, 50, 50, 50, 50, 50, 50]),
        ("trap_463_xbsightb", [0, 0, 0, 50, 50, 50, 50, 50]),
        ("trap_464_xbsightc", [0, 0, 0, 0, 50, 50, 50, 50]),
        ("trap_488_xbtwod", [0, 0, 2, 4, 6, 6, 6, 6]),
        ("trap_489_xbtrok", [0, 0, 0, 2, 4, 6, 6, 6]),
        ("trap_490_xbtiro", [0, 0, 0, 0, 2, 4, 6, 6]),
    ] {
        if let Some(cap) = caps.get((level - 1) as usize) {
            ctx.save["base"]["trapLimit"][trap] = json!(cap);
        }
    }
}

pub(in super::super) fn unlock_tech(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let id = string(req, "techId")?;
    let row = &ctx.data["developmentData"][id];
    ensure!(row.is_object(), "unknown sandbox V2 technology");
    let unlock = &ctx.save["tech"]["unlock"];
    if contains(unlock, id) {
        return Ok(json!({}));
    }
    let cost = number(&row["tokenCost"]);
    let available = number(&ctx.save["tech"]["token"]);
    ensure!(
        available >= cost,
        "insufficient sandbox V2 technology points"
    );
    ensure!(
        number(&ctx.save["base"]["baseLv"]) >= number(&row["limitBaseLevel"]),
        "sandbox V2 technology requires a higher base level"
    );
    ensure!(
        row["frontNodeId"]
            .as_str()
            .is_none_or(|id| id.is_empty() || contains(unlock, id)),
        "sandbox V2 technology prerequisite is locked"
    );
    ctx.save["tech"]["token"] = json!(available - cost);
    array_mut(&mut ctx.save["tech"]["unlock"]).push(json!(id));
    let suffix = id
        .rsplit('_')
        .next()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_default();
    match suffix {
        11 | 12 => {
            let rune = format!(
                "{}_tech_{}_down",
                ctx.topic,
                if suffix == 11 { "atkspeed" } else { "speed" }
            );
            let outposts = members(&ctx.save["main"]["map"]["node"])
                .filter(|(_, node)| ctx.node_type(node) == Some("HOME_OUTPOST"))
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            for node in outposts {
                push_unique(&mut ctx.save["buff"]["rune"]["node"][&node], &rune);
            }
        }
        17..=19 => {
            ctx.save["base"]["repairDiscount"] =
                json!(number(&ctx.save["base"]["repairDiscount"]) + [5, 7, 8][suffix - 17])
        }
        50..=54 => ctx.save["riftInfo"]["teamLv"] = json!(suffix - 48),
        _ => {
            let rune = tech_rune(suffix).map(|rune| format!("{}_tech_{rune}", ctx.topic));
            if let Some(rune) = rune.filter(|rune| ctx.data["runeDatas"][rune].is_object()) {
                push_unique(&mut ctx.save["buff"]["rune"]["global"], &rune);
            }
        }
    }
    Ok(json!({}))
}

fn tech_rune(index: usize) -> Option<&'static str> {
    Some(match index {
        1 => "factory_max_hp_lv1",
        2 => "factory_def_lv1",
        3 => "factory_max_hp_lv2",
        4 => "factory_def_lv2",
        5 => "factory_max_hp_lv3",
        6 => "factory_damage_resistance",
        7 => "battle_factory_def",
        8 => "battle_factory_magic_resist",
        9 => "battle_factory_def_ability_lv1",
        10 => "battle_factory_def_ability_lv2",
        20 => "wrkwrk_speed_lv1",
        21 => "wrkwrk_atkwood_lv1",
        22 => "wrkwrk_speed_lv2",
        23 => "wrkwrk_atkstone_lv1",
        24 => "wrkwrk_atkspeed",
        25 => "wrkwrk_atkiron_lv1",
        26 => "wrkwrk_atkiron_lv2",
        27 => "wrkwrk_atkwood_lv2",
        28 => "wrkwrk_atkstone_lv2",
        29 => "wfato_live_lv1",
        30 => "wfato_live_lv2",
        31 => "wfato_live_lv3",
        39 => "rain_lv1",
        40 => "rain_lv2",
        41 => "hot_lv1",
        42 => "hot_lv2",
        43 => "wind_lv1",
        44 => "wind_lv2",
        45 => "finish_view_lv1",
        46 => "finish_view_lv2",
        47 => "view_around",
        48 => "finish_view_lv3",
        49 => "show_enemy",
        _ => return None,
    })
}

fn starts_supply_week(ctx: &Context<'_>) -> bool {
    let period = number(&ctx.data["gameConst"]["daysBetweenAssessment"]);
    let day = number(&ctx.save["main"]["game"]["day"]);
    ctx.save["status"]["isRift"].as_bool() != Some(true)
        && period > 0
        && day > 0
        && (day - 1) % period == 0
}

pub(in super::super) fn set_supply(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let list = req["charList"]
        .as_array()
        .context("missing sandbox V2 logistics roster")?;
    ensure!(
        ctx.save["supply"]["unlock"].as_bool() == Some(true),
        "sandbox V2 logistics is locked"
    );
    ensure!(
        ctx.save["status"]["state"].as_i64() == Some(2) && starts_supply_week(ctx),
        "sandbox V2 logistics can only be assigned before a new week"
    );
    ensure!(
        list.len() as i64 <= number(&ctx.save["supply"]["slotCnt"]),
        "too many sandbox V2 logistics operators"
    );
    let mut unique = std::collections::BTreeSet::new();
    for id in list {
        let id = number(id);
        ensure!(
            id > 0
                && unique.insert(id)
                && ctx
                    .player
                    .get(&["troop", "chars", &id.to_string()])
                    .is_some(),
            "invalid sandbox V2 logistics operator"
        );
        ensure!(
            !values(&ctx.save["mission"]["squad"])
                .any(|squad| values(&squad["char"]).any(|inst| inst.as_i64() == Some(id))),
            "sandbox V2 operator is on expedition"
        );
    }
    ctx.save["supply"]["char"] = json!(list);
    Ok(json!({}))
}

pub(in super::super) fn remove_supply(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let id = req["charInstId"].as_i64().filter(|id| *id > 0)
        .context("invalid sandbox V2 logistics operator")?;
    array_mut(&mut ctx.save["supply"]["char"]).retain(|char| char.as_i64() != Some(id));
    daily::refresh_logistics_runes(ctx);
    Ok(json!({}))
}

fn home_stage<'a>(ctx: &'a Context<'_>) -> &'a Value {
    members(&ctx.save["main"]["map"]["node"])
        .find(|(_, node)| ctx.node_type(node) == Some("HOME"))
        .map_or(&Value::Null, |(id, _)| &ctx.save["main"]["stage"]["node"][id])
}
