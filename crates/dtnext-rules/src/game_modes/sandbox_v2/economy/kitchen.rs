use crate::game_modes::sandbox::ConfigValue;
use super::{
    accumulate, add_count, change_item, members, multiply, number, quantity, spend_items, string,
    values, Context,
};
use anyhow::{ensure, Context as _, Result};
use dtnext_rules_core::tables::SANDBOX_ITEM_TYPE;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(in super::super) fn extract(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let cost = ctx.data["basicConst"].config_positive("drinkCostOnce")?;
    let bottles = ctx.data["basicConst"].config_count("drinkMakeLimit")?;
    let limit = multiply(cost, bottles)?;
    let stamina = string(&ctx.data["basicConst"], "staminaItemId")?;
    let mut materials = BTreeMap::new();
    let mut foods = BTreeMap::new();
    let mut energy = 0;
    for item in values(&req["material"]) {
        let id = string(item, "id")?;
        let config = &ctx.data["drinkMatData"][id];
        ensure!(
            ctx.package.enum_text(SANDBOX_ITEM_TYPE, &config["type"]) == Some("FOODMAT"),
            "invalid sandbox V2 drink ingredient"
        );
        let count = quantity(item, limit)?;
        accumulate(&mut materials, id, count)?;
        energy = add_count(energy, multiply(config.config_count("count")?, count)?)?;
    }
    for item in values(&req["food"]) {
        let instance = string(item, "id")?;
        let food = &ctx.save["cook"]["food"][instance];
        let config = &ctx.data["drinkMatData"][string(food, "id")?];
        ensure!(
            ctx.package.enum_text(SANDBOX_ITEM_TYPE, &config["type"]) == Some("FOOD"),
            "invalid sandbox V2 drink ingredient"
        );
        let count = quantity(item, limit)?;
        accumulate(&mut foods, instance, count)?;
        energy = add_count(energy, multiply(config.config_count("count")?, count)?)?;
    }
    let rate = ctx.save["cook"]["extraDrink"].as_i64().unwrap_or(100);
    energy = multiply(energy, rate)? / 100;
    let old = super::item_count(ctx, stamina)?;
    let produced = add_count(old, energy)? / cost - old / cost;
    ensure!(
        (1..=bottles).contains(&produced),
        "sandbox V2 drink amount exceeds the batch limit or is empty"
    );
    for (&instance, &count) in &foods {
        ensure!(
            number(&ctx.save["cook"]["food"][instance]["count"]) >= count,
            "insufficient sandbox V2 food"
        );
    }
    spend_items(ctx, &materials)?;
    for (instance, count) in foods {
        spend_food(ctx, instance, count)?;
    }
    change_item(ctx, stamina, energy)?;
    Ok(json!({"item":{"id":stamina,"count":produced}}))
}

pub(in super::super) fn cook(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let count = quantity(req, ctx.data["basicConst"].config_count("workbenchMakeLimit")?)?;
    let mut main = ingredients(ctx, &req["main"], "MAIN", 3)?;
    ensure!(
        main.len() == 3,
        "sandbox V2 cooking requires three main ingredients"
    );
    let sub = ingredients(ctx, &req["sub"], "SUB", 2)?;
    main.sort_unstable();
    let id = members(&ctx.data["foodData"])
        .find_map(|(id, food)| {
            values(&food["recipes"])
                .any(|recipe| {
                    let mut recipe: Vec<&str> =
                        values(&recipe["mats"]).filter_map(Value::as_str).collect();
                    recipe.sort_unstable();
                    recipe == main
                })
                .then_some(id.as_str())
        })
        .unwrap_or(string(&ctx.data["basicConst"], "failedCookFood")?);
    let mut costs = BTreeMap::new();
    // 客户端不把固定的第 0 槽（水）放进 main；每份成品独立消耗 1 份。
    // 旧式 JSON 内容包没提供该字段时保留旧行为，不猜物品 ID。
    let legacy_json = ctx
        .package
        .table("sandbox_perm_table")
        .is_some_and(|table| table.json().is_some());
    match ctx.data["basicConst"].get("specialMatWater") {
        None if legacy_json => {}
        water => {
            let id = water
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .context("sandbox V2 cooking water is missing")?;
            accumulate(&mut costs, id, count)?;
        }
    }
    for material in main.into_iter().chain(sub.iter().copied()) {
        accumulate(&mut costs, material, count)?;
    }
    spend_items(ctx, &costs)?;
    let new_book = !ctx.save["cook"]["book"][id].is_number();
    let instance = add_food(ctx, id, &sub, count)?;
    let book = &mut ctx.save["cook"]["book"][id];
    *book = json!(add_count(number(book), count)?);
    super::super::world::record_craft(ctx, id, count);
    if !sub.is_empty() {
        super::achievement::record(ctx, "achieve_2_13", 1, 1);
    }
    super::achievement::add(ctx, "achieve_2_14", count, 30);
    let recipes = members(&ctx.save["cook"]["book"])
        .filter(|(id, _)| {
            id.rsplit('_')
                .next()
                .and_then(|suffix| suffix.parse::<i64>().ok())
                .is_some_and(|index| index <= 43)
        })
        .count() as i64;
    super::achievement::record(ctx, "achieve_2_15", recipes, 43);
    if ctx.data["foodData"][id]["duration"].as_i64() == Some(-1) {
        super::achievement::add(ctx, "achieve_2_29", count, 20);
    }
    Ok(json!({"instId":instance,"food":ctx.save["cook"]["food"][&instance],"newBook":new_book}))
}

fn ingredients<'a>(
    ctx: &Context<'_>,
    value: &'a Value,
    kind: &str,
    limit: usize,
) -> Result<Vec<&'a str>> {
    let mut items = Vec::new();
    for material in values(value) {
        let id = material
            .as_str()
            .context("invalid sandbox V2 food ingredient")?;
        ensure!(
            ctx.package.enum_text(
                "enum__Torappu_SandboxFoodMatType",
                &ctx.data["foodMatData"][id]["type"],
            ) == Some(kind),
            "invalid sandbox V2 food ingredient {id}"
        );
        items.push(id);
    }
    ensure!(items.len() <= limit, "too many sandbox V2 food ingredients");
    Ok(items)
}

pub(super) fn add_food(
    ctx: &mut Context<'_>,
    id: &str,
    ingredients: &[&str],
    count: i64,
) -> Result<String> {
    ensure!(
        ctx.data["foodData"][id].is_object(),
        "unknown sandbox V2 food {id}"
    );
    let mut ingredients = ingredients.to_vec();
    ingredients.sort_unstable();
    let sub = json!(ingredients);
    let food = &mut ctx.save["cook"]["food"];
    let existing = members(food)
        .find(|(_, entry)| entry["id"].as_str() == Some(id) && entry["sub"] == sub)
        .map(|(key, _)| key.clone());
    let instance = if let Some(existing) = existing {
        existing
    } else {
        let prior = members(food)
            .filter_map(|(key, _)| key.strip_prefix("f_")?.parse::<i64>().ok())
            .max()
            .unwrap_or_default();
        let serial = add_count(prior.max(number(&ctx.private["foodSerial"])), 1)?;
        ctx.private["foodSerial"] = json!(serial);
        format!("f_{serial}")
    };
    let next = add_count(number(&food[&instance]["count"]), count)?;
    food[&instance] = json!({"id":id,"sub":sub,"count":next});
    Ok(instance)
}

fn spend_food(ctx: &mut Context<'_>, instance: &str, count: i64) -> Result<()> {
    let food = &mut ctx.save["cook"]["food"];
    let remaining = add_count(number(&food[instance]["count"]), -count)?;
    if remaining == 0 {
        food.as_object_mut()
            .context("sandbox V2 food inventory is absent")?
            .remove(instance);
    } else {
        food[instance]["count"] = json!(remaining);
    }
    Ok(())
}

pub(super) fn spend_food_by_id(ctx: &mut Context<'_>, id: &str, mut count: i64) -> Result<()> {
    let instances: Vec<_> = members(&ctx.save["cook"]["food"])
        .filter(|(_, food)| food["id"].as_str() == Some(id))
        .map(|(key, food)| (key.clone(), number(&food["count"])))
        .collect();
    for (key, stock) in instances {
        let consume = count.min(stock);
        if consume > 0 {
            spend_food(ctx, &key, consume)?;
            count -= consume;
        }
        if count == 0 {
            break;
        }
    }
    ensure!(count == 0, "insufficient sandbox V2 food");
    Ok(())
}

pub(in super::super) fn eat(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let char_inst = req["charInstId"].as_i64().context("missing sandbox V2 operator")?;
    let key = char_inst.to_string();
    ensure!(
        char_inst > 0 && ctx.player.contains(&["troop", "chars", &key]),
        "unknown sandbox V2 operator"
    );
    let instance = string(req, "foodInstId")?;
    let food = ctx.save["cook"]["food"][instance].clone();
    let id = string(&food, "id")?;
    let data = &ctx.data["foodData"][id];
    let base_duration = data["duration"]
        .as_i64()
        .context("unknown sandbox V2 food recipe")?;
    let sub = values(&food["sub"])
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let bonus: i64 = sub
        .iter()
        .map(|ingredient| ctx.data["foodMatData"][ingredient].config_count("bonusDuration"))
        .sum::<Result<i64>>()?;
    let day = if base_duration < 0 {
        -1
    } else {
        (base_duration + bonus).min(ctx.data["basicConst"].config_count("maxFoodDuration")?)
    };
    let runes = food_runes(ctx, id, &sub);
    spend_food(ctx, instance, 1)?;
    ctx.save["troop"]["food"][&key] = json!({"id":id,"sub":sub,"day":day});
    ctx.save["buff"]["rune"]["char"][&key] = json!(runes);
    if day == -1 {
        let permanent = members(&ctx.save["troop"]["food"])
            .filter(|(_, food)| food["day"].as_i64() == Some(-1))
            .count();
        super::achievement::record(ctx, "achieve_2_28", permanent as i64, 6);
    }
    Ok(json!({}))
}

fn food_runes(ctx: &Context<'_>, id: &str, sub: &[&str]) -> Vec<String> {
    let data = &ctx.data["runeDatas"];
    let strengthened = sub
        .iter()
        .filter(|material| ctx.data["foodMatData"][material]["variantType"].as_i64() == Some(2))
        .count()
        == 2;
    let strong_rune = format!("{id}_x");
    let primary = if strengthened && data[&strong_rune].is_object() {
        strong_rune
    } else {
        id.to_owned()
    };
    let mut runes = Vec::new();
    if data[&primary].is_object() {
        runes.push(primary);
    }
    for ingredient in sub {
        let mat = &ctx.data["foodMatData"][ingredient];
        let suffix = match (number(&mat["variantType"]), ingredient.rsplit('_').next()) {
            (1, Some("egg")) => "atk",
            (1, Some("mushroom")) => "def",
            (1, Some("peper")) => "maxhp",
            (1, Some("sugar")) => "attackspeed",
            (1, Some("horn")) => "magicresistance",
            (3, Some("alcohol")) => "attackspeed_15",
            (3, Some("wings")) => "attackspeed_8",
            (3, Some("puree")) => "atk_15",
            (3, Some("mud")) => "atk_8",
            _ => continue,
        };
        let rune = format!("battle_sub_{suffix}");
        if data[&rune].is_object() {
            runes.push(rune);
        }
    }
    runes
}
