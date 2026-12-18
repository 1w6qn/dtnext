use dtnext_rules_core::character::{PROFESSION_ENUM, CHARACTER_TABLE, CHARS_CONTAINER};
use super::super::{
    array_mut, change_item, contains, item_count, members, multiply, number, quantity, string,
    values, Context,
};
use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(in crate::game_modes::sandbox_v2) fn daily_production(ctx: &mut Context<'_>) -> Result<Vec<Value>> {
    if ctx.save["status"]["isRift"].as_bool() == Some(true) {
        return Ok(Vec::new());
    }
    super::refresh_upgrade_progress(ctx)?;
    if ctx.save["shop"]["unlock"].as_bool() == Some(true) {
        let remaining = number(&ctx.save["shop"]["day"]);
        if remaining > 1 {
            ctx.save["shop"]["day"] = json!(remaining - 1);
        } else {
            refresh_shop(ctx);
        }
    }
    let day = number(&ctx.save["main"]["game"]["day"]);
    let stage = super::home_stage(ctx);
    let mut harvest = BTreeMap::<String, i64>::new();
    let field_bonus = tech_chance(ctx, 13, 14);
    let animal_bonus = tech_chance(ctx, 15, 16);
    let dry = ctx.save["main"]["map"]["season"]["type"].as_i64() == Some(1);
    for (index, building) in values(&stage["building"]).enumerate() {
        let id = building["key"].as_str().unwrap_or_default();
        let trap = ctx.data["itemTrapData"][id]["trapId"]
            .as_str()
            .unwrap_or_default();
        let (item, amount) = match trap {
            "trap_456_xbfarmm" if dry => ("wheat", 1),
            "trap_456_xbfarmm" => ("wheat", 2),
            "trap_488_xbtwod" => ("wood", 2),
            "trap_489_xbtrok" => ("stone", 1),
            "trap_490_xbtiro" => ("iron", 1),
            _ => continue,
        };
        if number(&building["hpRatio"]) > 0 {
            let doubles = draw(ctx, day, &format!("{trap}:{index}"), 100) < field_bonus;
            *harvest.entry(format!("{}_{item}", ctx.topic)).or_default() +=
                amount * if doubles { 2 } else { 1 };
        }
    }
    let mut animals = BTreeMap::<String, i64>::new();
    for room in values(&stage["animal"]) {
        for entry in values(&room["enemy"]) {
            let id = string(entry, "id")?;
            let animal = members(&ctx.data["livestockProduceData"])
                .find(|(_, row)| {
                    row["livestockItemId"].as_str() == Some(id)
                        || row["shinyLivestockItemId"].as_str() == Some(id)
                })
                .map(|(id, _)| id);
            if let Some(animal) = animal {
                *animals.entry(animal.clone()).or_default() += number(&entry["count"]);
            }
        }
    }
    for (animal, count) in animals {
        let (item, unit, cap) = match animal.as_str() {
            "enemy_7036_xbdeerb" | "enemy_7036_xbdeerb_2" => ("venison", 1, 12),
            "enemy_7037_xbbullb" | "enemy_7037_xbbullb_2" => ("beef", 1, 12),
            "enemy_7038_xbcrabb" | "enemy_7038_xbcrabb_2" | "enemy_7040_xbcrab2b" => {
                ("crab", 1, 15)
            }
            "enemy_7042_xbmothb" => ("poultry", 1, 12),
            "enemy_7055_xbsmib" => ("beak", 1, 6),
            "enemy_7058_xbrokb" => ("shell", 1, 6),
            "enemy_7048_xbditb" => ("water", 2, 24),
            "enemy_7052_xbcasb" => ("drop", 1, 6),
            "enemy_7050_xbnumb" => ("gold", 10, 45),
            "enemy_7039_xbbirdb" => ("supermeat", 1, 6),
            "enemy_7041_xbtorb" => ("ttlmeat", 1, 6),
            _ => continue,
        };
        let maximum = (count * unit).clamp(0, cap);
        let amount = draw(ctx, day, &animal, maximum + 1);
        let doubles = draw(ctx, day, &format!("{animal}:bonus"), 100) < animal_bonus;
        if amount > 0 {
            *harvest.entry(format!("{}_{item}", ctx.topic)).or_default() +=
                amount * if doubles { 2 } else { 1 };
        }
    }
    let mut report = Vec::new();
    for (id, count) in harvest {
        change_item(ctx, &id, count)?;
        ctx.mission("SandboxGainItems", count, Some(&id))?;
        let achievement = match id.rsplit('_').next() {
            Some("wood") => Some("achieve_2_25"),
            Some("stone") => Some("achieve_2_26"),
            Some("iron") => Some("achieve_2_27"),
            _ => None,
        };
        if let Some(id) = achievement {
            super::super::achievement::add(ctx, id, count, 100);
        }
        report.push(json!({"id":id,"count":count}));
    }
    Ok(report)
}

fn has_tech(ctx: &Context<'_>, index: i64) -> bool {
    contains(
        &ctx.save["tech"]["unlock"],
        &format!("{}_tech_{index}", ctx.topic),
    )
}

fn tech_chance(ctx: &Context<'_>, first: i64, second: i64) -> i64 {
    5 * i64::from(has_tech(ctx, first)) + 10 * i64::from(has_tech(ctx, second))
}

fn draw(ctx: &Context<'_>, day: i64, key: &str, range: i64) -> i64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in ctx
        .uid
        .bytes()
        .chain(ctx.topic.bytes())
        .chain(number(&ctx.save["status"]["ts"]).to_le_bytes())
        .chain(day.to_le_bytes())
        .chain(key.bytes())
    {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    (hash % range.max(1) as u64) as i64
}

pub(in crate::game_modes::sandbox_v2) fn shop_buy(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    ensure!(
        ctx.save["shop"]["unlock"].as_bool() == Some(true),
        "sandbox V2 shop is locked"
    );
    let index = req["index"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .context("invalid sandbox V2 shop index")?;
    let slot = &ctx.save["shop"]["slots"][index];
    let good_id = string(slot, "id")?;
    let stock = number(&slot["count"]);
    let count = quantity(req, stock)?;
    let good = &ctx.data["shopGoodData"][good_id];
    let coin = match good["coinType"].as_i64() {
        Some(0) => string(&ctx.data["basicConst"], "dimensioncoinItemId")?,
        Some(1) => string(&ctx.data["basicConst"], "goldItemId")?,
        _ => anyhow::bail!("unknown sandbox V2 shop currency"),
    };
    let id = string(good, "itemId")?;
    let unit_price = slot["price"]
        .as_i64()
        .filter(|price| *price > 0)
        .unwrap_or_else(|| number(&good["value"]));
    let price = multiply(unit_price, count)?;
    let received = multiply(number(&good["count"]), count)?;
    ensure!(received > 0, "invalid sandbox V2 shop goods");
    change_item(ctx, coin, -price)?;
    change_item(ctx, id, received)?;
    ctx.save["shop"]["slots"][index]["count"] = json!(stock - count);
    ctx.mission("SandboxGainItems", received, Some(id))?;
    if good["coinType"].as_i64() == Some(1) {
        super::super::achievement::add(ctx, "achieve_3_21", price, 5000);
    }
    Ok(json!({"item":{"id":id,"count":received}}))
}

pub(in crate::game_modes::sandbox_v2) fn refresh_shop(ctx: &mut Context<'_>) {
    if ctx.save["shop"]["unlock"].as_bool() != Some(true) {
        return;
    }
    let day = number(&ctx.save["main"]["game"]["day"]);
    let period = number(&ctx.data["gameConst"]["daysBetweenAssessment"]);
    let tier = if has_tech(ctx, 33) {
        "xlarge"
    } else if has_tech(ctx, 32) {
        "large"
    } else {
        "common"
    };
    let mut slots = Vec::new();
    let mut pools = Vec::new();
    if has_tech(ctx, 37) {
        pools.push(("dim", "diamond_5"));
    }
    if has_tech(ctx, 38) {
        pools.push(("dim", "building_t4_1"));
    }
    pools.extend([
        ("gold", "wood_50"),
        ("gold", "water_30"),
        ("gold", "stone_25"),
        ("gold", "iron_10"),
        ("gold", "diamond_2"),
        ("gold", "foodmat_t2_10"),
        ("gold", "building_t1_1"),
    ]);
    if has_tech(ctx, 35) {
        pools.push(("gold", "iron_15"));
    }
    if has_tech(ctx, 36) {
        pools.push(("gold", "food_2"));
    }
    if ctx.save["racing"]["unlock"].as_bool() == Some(true) {
        pools.push(("gold", "slugitem_20"));
    }
    for (currency, category) in pools {
        let pool = format!("{currency}_{tier}_{category}");
        let goods = || {
            members(&ctx.data["shopGoodData"])
                .filter(|(_, row)| row["itemPoolId"].as_str() == Some(pool.as_str()))
        };
        let total: i64 = goods().map(|(_, row)| number(&row["weight"])).sum();
        let mut remaining = draw(ctx, day, &pool, total);
        for (id, row) in goods() {
            remaining -= number(&row["weight"]);
            if remaining >= 0 {
                continue;
            }
            let mut slot = json!({"id":id,"count":row["stock"]});
            if has_tech(ctx, 34) {
                let discount = draw(ctx, day, &format!("{id}:discount"), 100);
                if discount < 20 {
                    let rate = if discount < 10 { 80 } else { 90 };
                    slot["price"] = json!(number(&row["value"]) * rate / 100);
                }
            }
            slots.push(slot);
            break;
        }
    }
    ctx.save["shop"]["slots"] = json!(slots);
    ctx.save["shop"]["day"] = json!(period);
    ctx.shop_refreshed = true;
}

pub(in crate::game_modes::sandbox_v2) fn settle_supply(ctx: &mut Context<'_>) -> Result<()> {
    let period = number(&ctx.data["gameConst"]["daysBetweenAssessment"]);
    let day = number(&ctx.save["main"]["game"]["day"]);
    if ctx.save["status"]["isRift"].as_bool() == Some(true)
        || period == 0
        || day == 0
        || (day - 1) % period != 0
    {
        return Ok(());
    }
    let slots = values(&ctx.save["supply"]["char"]).count() as i64;
    let step = number(&ctx.data["basicConst"]["logisticsDrinkCost"]).max(1);
    let cost = (slots + step - 1) / step * number(&ctx.data["basicConst"]["drinkCostOnce"]);
    let stamina = string(&ctx.data["basicConst"], "staminaItemId")?;
    let enabled = ctx.save["supply"]["unlock"].as_bool() == Some(true)
        && cost > 0
        && item_count(ctx, stamina)? >= cost;
    if enabled {
        change_item(ctx, stamina, -cost)?;
        super::super::achievement::record(ctx, "achieve_2_9", slots, 6);
        super::super::achievement::record(ctx, "achieve_2_10", slots, 12);
    }
    ctx.save["supply"]["enable"] = json!(enabled);
    refresh_logistics_runes(ctx);
    Ok(())
}

pub(super) fn refresh_logistics_runes(ctx: &mut Context<'_>) {
    let mut professions = BTreeMap::<String, i64>::new();
    if ctx.save["supply"]["enable"].as_bool() == Some(true) {
        for inst in values(&ctx.save["supply"]["char"]) {
            let Some(char) = ctx
                .player
                .get(&["troop", "chars", &number(inst).to_string()])
            else {
                continue;
            };
            let Some(id) = char["charId"].as_str() else {
                continue;
            };
            let Some(record) = ctx.package.record(CHARACTER_TABLE, CHARS_CONTAINER, id) else {
                continue;
            };
            let Some(suffix) = values(&ctx.data["logisticsData"])
                .find(|row| {
                    let expected = row["profession"].as_i64();
                    expected.is_some_and(|expected| {
                        record.i64("Profession") == Some(expected)
                            || record.str("Profession").is_some_and(|name| {
                                ctx.package
                                    .enum_name(PROFESSION_ENUM, expected)
                                    == Some(name)
                            })
                    })
                })
                .and_then(|row| row["id"].as_str()?.strip_prefix("entry"))
            else {
                continue;
            };
            let phase = number(&char["evolvePhase"]);
            let level = number(&char["level"]);
            let rarity = record.i64("Rarity").unwrap_or_default().to_string();
            let thresholds = &ctx.data["logisticsCharMapping"][&rarity][&phase.to_string()];
            let points = values(thresholds)
                .find(|row| level <= number(&row["levelUpperLimit"]))
                .map_or(1, |row| number(&row["charUpperLimit"]));
            *professions.entry(suffix.to_ascii_lowercase()).or_default() += points;
        }
    }
    let global = array_mut(&mut ctx.save["buff"]["rune"]["global"]);
    global.retain(|rune| !rune.as_str().is_some_and(|rune| rune.starts_with("entry_")));
    for (profession, points) in professions {
        let rune = format!("entry_{profession}_{}", points.clamp(1, 6));
        if ctx.data["runeDatas"][&rune].is_object() {
            global.push(json!(rune));
        }
    }
}
