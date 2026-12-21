mod achievement;
mod base;
mod kitchen;

use super::{Action, Context};
use anyhow::{bail, ensure, Context as _, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) use achievement::{add as add_achievement, record as record_achievement};
pub(super) use base::{
    daily_production, refresh_building_runes, refresh_upgrade_progress, settle_supply, sync_unlocks,
};

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    ensure!(
        matches!(ctx.save["status"]["state"].as_i64(), Some(1 | 2)),
        "sandbox V2 is not running"
    );
    ensure!(
        ctx.private["battle"].is_null() && ctx.private["racing"]["battle"].is_null(),
        "sandbox V2 battle is still running"
    );
    Ok(match action {
        Action::Extract => kitchen::extract(ctx, req)?,
        Action::Cook => kitchen::cook(ctx, req)?,
        Action::EatFood => kitchen::eat(ctx, req)?,
        Action::Build => craft(ctx, req)?,
        Action::Alchemy => alchemy(ctx, req)?,
        Action::ShopBuy => base::shop_buy(ctx, req)?,
        Action::HomeBuildSave => base::construct(ctx, req)?,
        Action::BaseUpgrade => base::upgrade(ctx)?,
        Action::UnlockTech => base::unlock_tech(ctx, req)?,
        Action::SetSupply => base::set_supply(ctx, req)?,
        Action::RemoveSupply => base::remove_supply(ctx, req)?,
        _ => bail!("unknown sandbox V2 economy operation"),
    })
}

pub(super) fn item_count(ctx: &Context<'_>, id: &str) -> Result<i64> {
    let count = match ctx.items[id]["itemType"].as_str() {
        Some("COIN") => number(&ctx.save["bank"]["coin"][id]),
        Some("BUILDING") => number(&ctx.save["build"]["building"][id]),
        Some("TACTICAL") => number(&ctx.save["build"]["tactical"][id]),
        Some("ANIMAL") => number(&ctx.save["build"]["animal"][id]),
        Some("STAMINAPOT") => number(&ctx.save["cook"]["drink"]),
        Some("SLUGITEM") => number(&ctx.save["racing"]["token"]),
        Some("CRAFT") => i64::from(contains(&ctx.save["bag"]["craft"], id)),
        Some("FOOD") => ctx.save["cook"]["food"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, food)| food["id"].as_str() == Some(id))
            .map(|(_, food)| number(&food["count"]))
            .try_fold(0_i64, |total, count| total.checked_add(count))
            .context("sandbox V2 food quantity overflow")?,
        Some("BUILDINGMAT" | "FOODMAT" | "SPECIALMAT") => number(&ctx.save["bag"]["material"][id]),
        _ => bail!("unknown sandbox V2 inventory item {id}"),
    };
    Ok(count)
}

pub(super) fn change_item(ctx: &mut Context<'_>, id: &str, amount: i64) -> Result<i64> {
    let count = item_count(ctx, id)?;
    if amount == 0 {
        return Ok(count);
    }
    let next = add_count(count, amount)?;
    match ctx.items[id]["itemType"].as_str() {
        Some("COIN") => ctx.save["bank"]["coin"][id] = json!(next),
        Some("BUILDING") => {
            ctx.save["build"]["building"][id] = json!(next);
            if amount > 0
                && !ctx.save["build"]["book"][id].is_number()
                && ctx.data["craftItemData"][id]["buildingUnlockDesc"].as_str()
                    == Some("物品获得解锁")
            {
                ctx.save["build"]["book"][id] = json!(0);
            }
        }
        Some("TACTICAL") => ctx.save["build"]["tactical"][id] = json!(next),
        Some("ANIMAL") => {
            ctx.save["build"]["animal"][id] = json!(next);
            if amount > 0 {
                unlock_hunting_recipe(ctx, id);
            }
        }
        Some("STAMINAPOT") => ctx.save["cook"]["drink"] = json!(next),
        Some("SLUGITEM") => ctx.save["racing"]["token"] = json!(next),
        Some("CRAFT") => {
            let craft = array_mut(&mut ctx.save["bag"]["craft"]);
            if next == 0 {
                craft.retain(|value| value.as_str() != Some(id));
                array_mut(&mut ctx.save["buff"]["rune"]["global"])
                    .retain(|rune| rune.as_str() != Some(id));
            } else if count == 0 {
                craft.push(json!(id));
                if ctx.data["runeDatas"][id].is_object() {
                    push_unique(&mut ctx.save["buff"]["rune"]["global"], id);
                }
                let count = values(&ctx.save["bag"]["craft"]).count() as i64;
                record_achievement(ctx, "achieve_3_22", count, 17);
            }
            return Ok(i64::from(next > 0));
        }
        Some("FOOD") if amount > 0 => {
            kitchen::add_food(ctx, id, &[], amount)?;
            if !ctx.save["cook"]["book"][id].is_number() {
                ctx.save["cook"]["book"][id] = json!(0);
            }
        }
        Some("FOOD") => kitchen::spend_food_by_id(ctx, id, -amount)?,
        Some("BUILDINGMAT" | "FOODMAT" | "SPECIALMAT") => {
            ctx.save["bag"]["material"][id] = json!(next);
        }
        _ => unreachable!(),
    }
    Ok(next)
}

fn unlock_hunting_recipe(ctx: &mut Context<'_>, animal: &str) {
    let index = match animal
        .strip_prefix(ctx.topic)
        .and_then(|id| id.strip_prefix("_animal_"))
    {
        Some("24") => 44,
        Some("34") => 45,
        Some("21") => 46,
        Some("31") => 47,
        Some("22") => 48,
        Some("32") => 49,
        _ => return,
    };
    let id = format!("{}_tactical_{index}", ctx.topic);
    if ctx.data["craftItemData"][&id].is_object() && !ctx.save["build"]["book"][&id].is_number() {
        ctx.save["build"]["book"][&id] = json!(0);
    }
}

fn craft(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    base::sync_unlocks(ctx);
    let id = string(req, "itemId")?;
    let count = quantity(req, number(&ctx.data["basicConst"]["workbenchMakeLimit"]))?;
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
    let output = multiply(number(&recipe["outputRatio"]), count)?;
    ensure!(output > 0, "sandbox V2 craft recipe has no output");
    spend_items(ctx, &costs)?;
    change_item(ctx, id, output)?;
    record_crafted(ctx, id, output)?;
    let auto_squad = req["autoSquad"]
        .as_bool()
        .unwrap_or_else(|| req["autoSquad"].as_i64() == Some(1));
    let to_squad = auto_squad && add_squad_tool(ctx, id);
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

fn add_squad_tool(ctx: &mut Context<'_>, id: &str) -> bool {
    let limit = number(&ctx.data["basicConst"]["toolboxCapacity"]) as usize;
    let count = number(&ctx.data["basicConst"]["toolCntLimitInSquad"]);
    let building = ctx.trap_type(&ctx.data["itemTrapData"][id]);
    if !matches!(building, Some("BATTLE" | "TACTICAL")) || count <= 0 {
        return false;
    }
    let Some(squads) = ctx.save["troop"]["squad"].as_array_mut() else {
        return false;
    };
    let mut added = false;
    for squad in squads {
        let tools = array_mut(&mut squad["tools"]);
        if tools.len() < limit && !tools.iter().any(|item| item.as_str() == Some(id)) {
            tools.push(json!(id));
            added = true;
        }
    }
    added
}

fn record_crafted(ctx: &mut Context<'_>, id: &str, count: i64) -> Result<()> {
    let book = &mut ctx.save["build"]["book"][id];
    *book = json!(add_count(number(book), count)?);
    Ok(())
}

fn alchemy(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    base::sync_unlocks(ctx);
    let id = string(req, "recipeId")?;
    let count = quantity(req, number(&ctx.data["basicConst"]["workbenchMakeLimit"]))?;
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
            multiply(number(&item["count"]), count)?,
        )?;
    }
    let produced = multiply(number(&recipe["onceAlchemyRatio"]), count)?;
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

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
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
    items
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, value)| Ok((id.as_str(), multiply(number(value), count)?)))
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

fn array_mut(value: &mut Value) -> &mut Vec<Value> {
    if !value.is_array() {
        *value = json!([]);
    }
    value.as_array_mut().expect("initialized sandbox V2 array")
}

fn contains(value: &Value, needle: &str) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(needle)))
}

fn push_unique(value: &mut Value, item: &str) {
    if !contains(value, item) {
        array_mut(value).push(json!(item));
    }
}

fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn members(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}
