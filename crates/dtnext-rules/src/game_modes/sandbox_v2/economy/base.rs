mod construct;
mod daily {
    use crate::game_modes::sandbox::ConfigValue;
    use dtnext_rules_core::character::{char_row, CHARACTER_TABLE, CHARS_CONTAINER};
    use super::super::{
        array_mut, change_item, contains, item_count, members, multiply, number, quantity, string,
        values, Context,
    };
    use anyhow::{ensure, Context as _, Result};
    use dtnext_rules_core::prelude::*;
    use std::collections::BTreeMap;

    pub(in crate::game_modes::sandbox_v2) fn daily_production(ctx: &mut Context<'_>) -> Result<Vec<Value>> {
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

    pub(in crate::game_modes::sandbox_v2) fn settle_supply(ctx: &mut Context<'_>) -> Result<()> {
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
                let record = some_or!(ctx.package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id), continue);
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
}

use crate::game_modes::sandbox::ConfigValue;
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

pub(in crate::game_modes::sandbox_v2) fn sync_unlocks(ctx: &mut Context<'_>) -> Result<()> {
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
    if level > 0 {
        let row = level_config(ctx.data, level).context("缺少生息演算基地等级配置")?;
        ctx.save["supply"]["slotCnt"] = json!(row.config_count("entryCount")?);
    }
    let basic = &ctx.data["basicConst"];
    let game = &ctx.data["gameConst"];
    ctx.save["supply"]["unlock"] = json!(level >= basic.config_count("logisticsUnlockLevel")?);
    ctx.save["base"]["portableUnlock"] =
        json!(level >= game.config_count("portableConstructUnlockLevel")?);
    ctx.save["base"]["outpostUnlock"] =
        json!(level >= game.config_count("outpostConstructUnlockLevel")?);
    if level >= 2 && ctx.save["shop"]["unlock"].as_bool() != Some(true) {
        ctx.save["shop"]["unlock"] = json!(true);
        daily::refresh_shop(ctx)?;
    }
    construct::refresh_alchemy(ctx);
    Ok(())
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
    sync_unlocks(ctx)?;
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
    let node = ctx.technology(id)?;
    let unlock = &ctx.save["tech"]["unlock"];
    if contains(unlock, id) {
        return Ok(json!({}));
    }
    let cost = node.cost;
    let available = number(&ctx.save["tech"]["token"]);
    ensure!(
        available >= cost,
        "insufficient sandbox V2 technology points"
    );
    ensure!(
        number(&ctx.save["base"]["baseLv"]) >= node.base_level,
        "sandbox V2 technology requires a higher base level"
    );
    ensure!(
        node.prerequisite.is_none_or(|id| contains(unlock, id)),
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

fn starts_supply_week(ctx: &Context<'_>) -> Result<bool> {
    let period = ctx.data["gameConst"].config_positive("daysBetweenAssessment")?;
    let day = number(&ctx.save["main"]["game"]["day"]);
    Ok(ctx.save["status"]["isRift"].as_bool() != Some(true)
        && day > 0
        && (day - 1) % period == 0)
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
        ctx.save["status"]["state"].as_i64() == Some(2) && starts_supply_week(ctx)?,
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
    daily::refresh_logistics_runes(ctx)?;
    Ok(json!({}))
}

fn home_stage<'a>(ctx: &'a Context<'_>) -> &'a Value {
    members(&ctx.save["main"]["map"]["node"])
        .find(|(_, node)| ctx.node_type(node) == Some("HOME"))
        .map_or(&Value::Null, |(id, _)| &ctx.save["main"]["stage"]["node"][id])
}
