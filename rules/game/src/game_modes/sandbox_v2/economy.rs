mod achievement {
    use super::{array_mut, contains, number, Context};
    use serde_json::json;

    pub(in crate::game_modes::sandbox_v2) fn add(ctx: &mut Context<'_>, id: &str, increment: i64, threshold: i64) {
        let previous = number(&ctx.save["collect"]["pending"]["achievement"][id][0]);
        record(ctx, id, previous.saturating_add(increment), threshold);
    }

    pub(in crate::game_modes::sandbox_v2) fn record(
        ctx: &mut Context<'_>,
        id: &str,
        progress: i64,
        threshold: i64,
    ) {
        let collect = &mut ctx.save["collect"];
        if !ctx.data["achievementData"][id].is_object()
            || contains(&collect["complete"]["achievement"], id)
        {
            return;
        }
        let saved = &collect["pending"]["achievement"][id];
        let progress = progress.max(number(&saved[0]));
        let threshold = saved[1]
            .as_i64()
            .filter(|threshold| *threshold > 0)
            .unwrap_or(threshold);
        if progress >= threshold {
            array_mut(&mut collect["complete"]["achievement"]).push(json!(id));
            if let Some(pending) = collect["pending"]["achievement"].as_object_mut() {
                pending.remove(id);
            }
        } else if progress > 0 {
            collect["pending"]["achievement"][id] = json!([progress, threshold]);
        }
    }
}
mod base;
mod kitchen;

use crate::game_modes::progress::append_once;
use crate::game_modes::sandbox::ConfigValue;
use super::{array_mut, number, Context};
use anyhow::{bail, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

pub(super) use achievement::{add as add_achievement, record as record_achievement};
pub(super) use kitchen::{cook, eat, extract};
pub(super) use base::{
    construct, shop_buy, upgrade, unlock_tech, set_supply, remove_supply,
    daily_production, refresh_building_runes, refresh_upgrade_progress, settle_supply, sync_unlocks,
};

pub(super) fn require_running(ctx: &Context<'_>) -> Result<()> {
    ensure!(
        matches!(ctx.save["status"]["state"].as_i64(), Some(1 | 2)),
        "sandbox V2 is not running"
    );
    ensure!(
        ctx.private["battle"].is_null() && ctx.private["racing"]["battle"].is_null(),
        "sandbox V2 battle is still running"
    );
    Ok(())
}

enum ItemSlot {
    Stack(&'static str, &'static str),
    Counter(&'static str, &'static str),
    Craft,
    Food,
}

fn inventory_item(ctx: &Context<'_>, id: &str) -> Result<(ItemSlot, i64)> {
    let slot = match ctx.items[id]["itemType"].as_str() {
        Some("COIN") => ItemSlot::Stack("bank", "coin"),
        Some("BUILDING") => ItemSlot::Stack("build", "building"),
        Some("TACTICAL") => ItemSlot::Stack("build", "tactical"),
        Some("ANIMAL") => ItemSlot::Stack("build", "animal"),
        Some("STAMINAPOT") => ItemSlot::Counter("cook", "drink"),
        Some("SLUGITEM") => ItemSlot::Counter("racing", "token"),
        Some("CRAFT") => ItemSlot::Craft,
        Some("FOOD") => ItemSlot::Food,
        Some("BUILDINGMAT" | "FOODMAT" | "SPECIALMAT") => ItemSlot::Stack("bag", "material"),
        _ => bail!("unknown sandbox V2 inventory item {id}"),
    };
    let count = match slot {
        ItemSlot::Stack(section, field) => number(&ctx.save[section][field][id]),
        ItemSlot::Counter(section, field) => number(&ctx.save[section][field]),
        ItemSlot::Craft => i64::from(contains(&ctx.save["bag"]["craft"], id)),
        ItemSlot::Food => members(&ctx.save["cook"]["food"])
            .filter(|(_, food)| food["id"].as_str() == Some(id))
            .map(|(_, food)| number(&food["count"]))
            .try_fold(0_i64, |total, count| total.checked_add(count))
            .context("sandbox V2 food quantity overflow")?,
    };
    Ok((slot, count))
}

pub(super) fn item_count(ctx: &Context<'_>, id: &str) -> Result<i64> {
    inventory_item(ctx, id).map(|(_, count)| count)
}

pub(super) fn change_item(ctx: &mut Context<'_>, id: &str, amount: i64) -> Result<i64> {
    let (slot, count) = inventory_item(ctx, id)?;
    if amount == 0 {
        return Ok(count);
    }
    let next = add_count(count, amount)?;
    match slot {
        ItemSlot::Stack(section, field) => {
            ctx.save[section][field][id] = json!(next);
            if amount > 0 {
                unlock_recipe_on_gain(ctx, id);
            }
        }
        ItemSlot::Counter(section, field) => ctx.save[section][field] = json!(next),
        ItemSlot::Craft => {
            let craft = array_mut(&mut ctx.save["bag"]["craft"]);
            if next == 0 {
                craft.retain(|value| value.as_str() != Some(id));
                array_mut(&mut ctx.save["buff"]["rune"]["global"])
                    .retain(|rune| rune.as_str() != Some(id));
            } else if count == 0 {
                craft.push(json!(id));
                if ctx.data["runeDatas"][id].is_object() {
                    append_once(&mut ctx.save["buff"]["rune"]["global"], id);
                }
                let count = values(&ctx.save["bag"]["craft"]).count() as i64;
                record_achievement(ctx, "achieve_3_22", count, 17);
            }
            return Ok(i64::from(next > 0));
        }
        ItemSlot::Food if amount > 0 => {
            kitchen::add_food(ctx, id, &[], amount)?;
            if values(&ctx.data["foodData"][id]["recipes"]).next().is_some()
                && !ctx.save["cook"]["book"][id].is_number()
            {
                ctx.save["cook"]["book"][id] = json!(0);
            }
        }
        ItemSlot::Food => kitchen::spend_food_by_id(ctx, id, -amount)?,
    }
    Ok(next)
}

fn unlock_recipe_on_gain(ctx: &mut Context<'_>, item: &str) {
    let tactical;
    let recipe = match ctx.items[item]["itemType"].as_str() {
        Some("BUILDING")
            if ctx.data["craftItemData"][item]["buildingUnlockDesc"] == "物品获得解锁" => item,
        Some("ANIMAL") => {
            let index = match item.strip_prefix(ctx.topic).and_then(|id| id.strip_prefix("_animal_")) {
                Some("24") => 44,
                Some("34") => 45,
                Some("21") => 46,
                Some("31") => 47,
                Some("22") => 48,
                Some("32") => 49,
                _ => return,
            };
            tactical = format!("{}_tactical_{index}", ctx.topic);
            tactical.as_str()
        }
        _ => return,
    };
    if ctx.data["craftItemData"][recipe].is_object() && !ctx.save["build"]["book"][recipe].is_number() {
        ctx.save["build"]["book"][recipe] = json!(0);
    }
}

pub(super) fn craft(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    base::sync_unlocks(ctx)?;
    let id = string(req, "itemId")?;
    let count = quantity(req, ctx.data["basicConst"].config_count("workbenchMakeLimit")?)?;
    let recipe = &ctx.data["craftItemData"][id];
    ensure!(recipe.is_object(), "unknown sandbox V2 craft recipe");
    ensure!(
        ctx.save["build"]["book"][id].is_number(),
        "sandbox V2 craft recipe is locked"
    );
    ensure!(
        recipe["materialItems"].is_object(),
        "sandbox V2 item is only available through an in-place upgrade"
    );
    let costs = material_costs(&recipe["materialItems"], count)?;
    let output = multiply(recipe.config_count("outputRatio")?, count)?;
    ensure!(output > 0, "sandbox V2 craft recipe has no output");
    spend_items(ctx, &costs)?;
    change_item(ctx, id, output)?;
    record_crafted(ctx, id, output)?;
    let to_squad = (req["autoSquad"] == true || req["autoSquad"] == 1) && add_squad_tool(ctx, id)?;
    let kind = ctx.items[id]["itemType"]
        .as_str()
        .context("sandbox V2 craft has no item type")?;
    if kind == "TACTICAL" {
        add_achievement(ctx, "achieve_2_11", output, 20);
        add_achievement(ctx, "achieve_2_12", output, 60);
    }
    ctx.mission("SandboxBuildItemType", output, Some(kind))?;
    super::world::record_craft(ctx, id, output);
    Ok(json!({"item":{"id":id,"count":output},"toSquad":to_squad}))
}

fn add_squad_tool(ctx: &mut Context<'_>, id: &str) -> Result<bool> {
    let limit = ctx.data["basicConst"].config_count("toolboxCapacity")? as usize;
    let count = ctx.data["basicConst"].config_count("toolCntLimitInSquad")?;
    let building = ctx.trap_type(&ctx.data["itemTrapData"][id]);
    if !matches!(building, Some("BATTLE" | "TACTICAL")) || count <= 0 {
        return Ok(false);
    }
    let squads = some_or!(ctx.save["troop"]["squad"].as_array_mut(), return Ok(false));
    let mut added = false;
    for squad in squads {
        let tools = array_mut(&mut squad["tools"]);
        if tools.len() < limit && !tools.iter().any(|item| item.as_str() == Some(id)) {
            tools.push(json!(id));
            added = true;
        }
    }
    Ok(added)
}

fn record_crafted(ctx: &mut Context<'_>, id: &str, count: i64) -> Result<()> {
    let book = &mut ctx.save["build"]["book"][id];
    *book = json!(add_count(number(book), count)?);
    Ok(())
}

pub(super) fn alchemy(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    base::sync_unlocks(ctx)?;
    let id = string(req, "recipeId")?;
    let count = quantity(req, ctx.data["basicConst"].config_count("workbenchMakeLimit")?)?;
    let recipe = &ctx.data["alchemyRecipeData"][id];
    ensure!(
        recipe.is_object() && contains(&ctx.save["bank"]["book"], id),
        "sandbox V2 alchemy recipe is locked"
    );
    let output = string(recipe, "itemId")?;
    let items = recipe["materials"]
        .as_array()
        .context("sandbox V2 alchemy has no material list")?;
    let mut costs = BTreeMap::new();
    for item in items {
        accumulate(
            &mut costs,
            string(item, "itemId")?,
            multiply(item.config_count("count")?, count)?,
        )?;
    }
    let produced = multiply(recipe.config_count("onceAlchemyRatio")?, count)?;
    ensure!(produced > 0, "sandbox V2 alchemy recipe has no output");
    spend_items(ctx, &costs)?;
    change_item(ctx, output, produced)?;
    ctx.mission("SandboxGainItems", produced, Some(output))?;
    Ok(json!({"item":{"id":output,"count":produced}}))
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .with_context(|| format!("missing sandbox V2 {field}"))
}

fn quantity(req: &Value, limit: i64) -> Result<i64> {
    req["count"].as_i64()
        .filter(|count| (1..=limit).contains(count))
        .context("invalid sandbox V2 quantity")
}

fn multiply(unit: i64, count: i64) -> Result<i64> {
    ensure!(unit >= 0 && count >= 0, "invalid sandbox V2 quantity");
    unit.checked_mul(count)
        .context("sandbox V2 quantity overflow")
}

fn add_count(count: i64, change: i64) -> Result<i64> {
    let next = count
        .checked_add(change)
        .context("sandbox V2 quantity overflow")?;
    ensure!(
        (0..=i64::from(i32::MAX)).contains(&next),
        "invalid sandbox V2 inventory quantity"
    );
    Ok(next)
}

fn accumulate<'a>(items: &mut BTreeMap<&'a str, i64>, id: &'a str, count: i64) -> Result<()> {
    let entry = items.entry(id).or_default();
    *entry = add_count(*entry, count)?;
    Ok(())
}

fn material_costs(items: &Value, count: i64) -> Result<BTreeMap<&str, i64>> {
    items.as_object().context("生息演算材料消耗表缺失或无效")?
        .keys()
        .map(|id| Ok((id.as_str(), multiply(items.config_count(id)?, count)?)))
        .collect()
}

fn spend_items(ctx: &mut Context<'_>, costs: &BTreeMap<&str, i64>) -> Result<()> {
    for (&id, &count) in costs {
        if count > 0 {
            ensure!(
                item_count(ctx, id)? >= count,
                "insufficient sandbox V2 material {id}"
            );
        }
    }
    for (&id, &count) in costs {
        if count > 0 {
            change_item(ctx, id, -count)?;
        }
    }
    Ok(())
}

fn contains(value: &Value, needle: &str) -> bool {
    values(value).any(|item| item == needle)
}

fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.array_items()
}

fn members(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.object_entries()
}
