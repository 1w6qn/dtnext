use crate::modes::sandbox::ConfigValue;
use dtnext_rules_core::character::char_row;
use super::super::{
    array_mut, change_item, contains, item_count, members, multiply, number, quantity, string,
    values, Context,
};
use anyhow::{ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

pub(in crate::modes::sandbox::v2) fn daily_production(ctx: &mut Context<'_>) -> Result<Vec<Value>> {
    super::refresh_upgrade_progress(ctx)?;
    if ctx.save["shop"]["unlock"].as_bool() == Some(true) {
        let remaining = number(&ctx.save["shop"]["day"]);
        if remaining > 1 {
            ctx.save["shop"]["day"] = json!(remaining - 1);
        } else {
            refresh_shop(ctx)?;
        }
    }
    let day = number(&ctx.save["main"]["game"]["day"]);
    let stage = super::home_stage(ctx);
    let mut harvest = BTreeMap::<String, i64>::new();
    let field_bonus = tech_chance(ctx, 13, 14);
    let animal_bonus = tech_chance(ctx, 15, 16);
    let dry = matches!(ctx.save["main"]["map"]["season"]["type"].as_i64(), Some(1 | 3));
    for (index, building) in values(&stage["building"]).enumerate() {
        if number(&building["hpRatio"]) <= 0 {
            continue;
        }
        let id = string(building, "key")?;
        let trap = string(&ctx.data["itemTrapData"][id], "trapId")?;
        let (item, amount) = match trap {
            "trap_456_xbfarmm" if dry => ("wheat", 1),
            "trap_456_xbfarmm" => ("wheat", 2),
            "trap_488_xbtwod" => ("wood", 2),
            "trap_489_xbtrok" => ("stone", 1),
            "trap_490_xbtiro" => ("iron", 1),
            _ => continue,
        };
        let doubles = draw(ctx, day, &format!("{trap}:{index}"), 100) < field_bonus;
        *harvest.entry(format!("{}_{item}", ctx.topic)).or_default() +=
            amount * if doubles { 2 } else { 1 };
    }
    let mut animals = BTreeMap::<&str, i64>::new();
    for room in values(&stage["animal"]) {
        for entry in values(&room["enemy"]) {
            let id = string(entry, "id")?;
            let (animal, _) = super::livestock(ctx.data, id)?;
            *animals.entry(animal).or_default() += number(&entry["count"]);
        }
    }
    for (animal, count) in animals {
        let (item, unit, cap) = match animal {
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
        let amount = draw(ctx, day, animal, maximum + 1);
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
    let hash = crate::random::fnv1a(&[
        ctx.uid.as_bytes(), ctx.topic.as_bytes(), &number(&ctx.save["status"]["ts"]).to_le_bytes(),
        &day.to_le_bytes(), key.as_bytes(),
    ]);
    (hash % range.max(1) as u64) as i64
}

pub(in crate::modes::sandbox::v2) fn shop_buy(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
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
    let unit_price = match slot.get("price") {
        None | Some(Value::Null) => good.config_count("value")?,
        Some(_) => slot.config_count("price")?,
    };
    let price = multiply(unit_price, count)?;
    let received = multiply(good.config_count("count")?, count)?;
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

pub(super) fn refresh_shop(ctx: &mut Context<'_>) -> Result<()> {
    let day = number(&ctx.save["main"]["game"]["day"]);
    let period = ctx.data["gameConst"].config_positive("daysBetweenAssessment")?;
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
        let total = goods().map(|(_, row)| row.config_count("weight")).sum::<Result<i64>>()?;
        ensure!(total > 0, "生息演算商店商品池 {pool} 缺失或权重无效");
        let mut remaining = draw(ctx, day, &pool, total);
        for (id, row) in goods() {
            remaining -= row.config_count("weight")?;
            if remaining >= 0 {
                continue;
            }
            let mut slot = json!({"id":id,"count":row.config_count("stock")?});
            if has_tech(ctx, 34) {
                let discount = draw(ctx, day, &format!("{id}:discount"), 100);
                if discount < 20 {
                    let rate = if discount < 10 { 80 } else { 90 };
                    slot["price"] = json!(row.config_count("value")? * rate / 100);
                }
            }
            slots.push(slot);
            break;
        }
    }
    ctx.save["shop"]["slots"] = json!(slots);
    ctx.save["shop"]["day"] = json!(period);
    ctx.mode.shop_refreshed = true;
    Ok(())
}

pub(in crate::modes::sandbox::v2) fn settle_supply(ctx: &mut Context<'_>) -> Result<()> {
    if !super::starts_supply_week(ctx)? {
        return Ok(());
    }
    let slots = values(&ctx.save["supply"]["char"]).count() as i64;
    let step = ctx.data["basicConst"].config_positive("logisticsDrinkCost")?;
    let cost = (slots + step - 1) / step * ctx.data["basicConst"].config_positive("drinkCostOnce")?;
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
    refresh_logistics_runes(ctx)?;
    Ok(())
}

pub(super) fn refresh_logistics_runes(ctx: &mut Context<'_>) -> Result<()> {
    let mut professions = BTreeMap::<String, i64>::new();
    if ctx.save["supply"]["enable"].as_bool() == Some(true) {
        for inst in values(&ctx.save["supply"]["char"]) {
            let char = some_or!(char_row(ctx.player, number(inst)), continue);
            let id = some_or!(char.get_str("charId"), continue);
            let record = some_or!(ctx.package.character(&id), continue);
            let profession = record.enum_value("Profession").context("后勤干员职业无效")?;
            let Some(suffix) = values(&ctx.data["logisticsData"])
                .find(|row| row["profession"].as_i64() == Some(profession))
                .and_then(|row| row["id"].as_str()?.strip_prefix("entry"))
            else {
                continue;
            };
            let phase = char.get_i64_or_zero("evolvePhase");
            let level = char.get_i64_or_zero("level");
            let rarity = dtnext_rules_core::character::character_rarity(&record)
                .context("后勤干员稀有度无效")?.to_string();
            let thresholds = &ctx.data["logisticsCharMapping"][&rarity][&phase.to_string()];
            let points = values(thresholds)
                .find(|row| row["levelUpperLimit"].as_i64().is_some_and(|limit| level <= limit))
                .and_then(|row| row["charUpperLimit"].as_i64())
                .context("后勤干员等级档位无效")?;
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
    Ok(())
}
