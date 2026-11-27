use super::*;

fn has_tech(ctx: &Context<'_>, key: &str) -> bool {
    list(&ctx.save["tech"]["unlock"]).contains(&json!(format!("{}_{key}", ctx.topic)))
}

fn grant_initial(ctx: &mut Context<'_>, item: &str, count: i64) -> Result<()> {
    let id = format!("{}_{item}", ctx.topic);
    if ctx.items[&id].is_object() {
        run_item(ctx, &id, count)?;
        add_count(
            &mut ctx.save["current"]["effect"]["initGainItem"],
            &id,
            count,
            i32::MAX.into(),
        )?;
    }
    Ok(())
}

fn rune(ctx: &mut Context<'_>, name: &str) -> Result<()> {
    if ctx.data["runeDatas"][name].is_object() {
        add_unique(&mut ctx.save["current"]["effect"]["rune"], json!(name))?;
    }
    Ok(())
}

pub(super) fn apply_base(ctx: &mut Context<'_>) -> Result<()> {
    let count = |kind: &str, id: i64| {
        let key = format!("{}_building_base_{kind}_{id}", ctx.topic);
        list(&ctx.save["base"]["building"][key]).len() as i64
    };
    let mut supplies = [0; 5];
    for (index, amount) in supplies.iter_mut().enumerate() {
        let id = 5 + 2 * index as i64;
        *amount = count("settlement", id) + count("settlement", id + 1);
    }
    let pens = count("agriculture", 6) + count("agriculture", 5) / 9;
    let rice = count("agriculture", 1) + count("agriculture", 2);
    let flax = count("agriculture", 3) + count("agriculture", 4);
    for (name, count) in [
        ("tactical_1", supplies[0]),
        ("tactical_3", supplies[1]),
        ("tactical_12", supplies[2]),
        ("building_infrastructure_3", supplies[3]),
        ("tactical_7", supplies[4]),
        ("tactical_11", pens),
    ] {
        if count > 0 {
            grant_initial(ctx, name, count.min(2))?;
        }
    }
    for (rune, count) in [("sandbox_v3_base_fmr", rice), ("sandbox_v3_base_fmf", flax)] {
        if count > 0 && ctx.data["runeDatas"][rune].is_object() {
            let runes = ctx.save["current"]["effect"]["rune"]
                .as_array_mut()
                .context("缺少开局符文清单")?;
            runes.extend((0..count.min(5)).map(|_| json!(rune)));
        }
    }
    Ok(())
}

pub(super) fn apply_tech(ctx: &mut Context<'_>) -> Result<()> {
    for (tech, effect) in [
        (1, "talent_3_lv1"),
        (2, "talent_4_lv1"),
        (3, "talent_1"),
        (4, "weather_heat[ex]"),
        (5, "talent_6_lv1"),
        (6, "talent_5_lv1"),
        (7, "talent_3_lv2"),
        (8, "talent_2_lv1"),
        (9, "talent_7_lv1"),
        (10, "talent_5_lv2"),
        (11, "talent_4_lv2"),
        (12, "weather_storm[ex]"),
        (13, "talent_2_lv2"),
        (14, "talent_6_lv2"),
        (15, "weather_lightning[ex]"),
        (16, "talent_7_lv2"),
        (17, "weather_rain[ex]"),
        (18, "talent_8"),
    ] {
        if has_tech(ctx, &format!("tech_explore_{tech}")) {
            rune(ctx, &format!("sandbox_v3_{effect}"))?;
        }
    }
    for (tech, items) in [
        (1, &[("wheat", 3), ("water", 3)][..]),
        (3, &[("poultry", 3), ("crab", 3)]),
        (4, &[("beef", 3), ("venison", 3)]),
        (12, &[("gold", 20)]),
        (16, &[("gold", 40)]),
        (20, &[("supermeat", 3)]),
        (
            21,
            &[
                ("recipe_infrastructure_4", 1),
                ("recipe_infrastructure_5", 1),
                ("recipe_tactical_2", 1),
            ],
        ),
        (
            22,
            &[
                ("recipe_tactical_1", 1),
                ("recipe_tactical_6", 1),
                ("recipe_tactical_7", 1),
            ],
        ),
        (23, &[("recipe_infrastructure_12", 1)]),
    ] {
        if has_tech(ctx, &format!("tech_initial_{tech}")) {
            for &(item, count) in items {
                grant_initial(ctx, item, count)?;
            }
        }
    }
    for (tech, key, count) in [
        (1, "shopRefreshDiscount", 10),
        (6, "shopRefreshDiscount", 10),
        (3, "taskRefreshAdd", 1),
        (5, "taskRefreshAdd", 1),
        (11, "taskRefreshAdd", 1),
        (4, "shopSlotAdd", 1),
        (12, "shopSlotAdd", 1),
        (9, "shopDiscountRate", 10),
        (14, "shopDiscountRate", 20),
        (16, "shopRefreshFree", 1),
    ] {
        if has_tech(ctx, &format!("tech_resource_{tech}")) {
            let value = &mut ctx.save["current"]["effect"][key];
            *value = json!(number(value) + count);
        }
    }
    let common_material = i64::from(has_tech(ctx, "tech_resource_2")) * 10;
    let rare_material = i64::from(has_tech(ctx, "tech_resource_10")) * 5;
    let common_food = i64::from(has_tech(ctx, "tech_resource_7")) * 3
        + i64::from(has_tech(ctx, "tech_resource_8")) * 6;
    let rare_food =
        i64::from(has_tech(ctx, "tech_resource_13")) + i64::from(has_tech(ctx, "tech_resource_15"));
    for (id, good) in rows(&ctx.data["shopGoodData"])? {
        let name = good["itemId"].as_str().unwrap_or_default();
        let name = name
            .strip_prefix(ctx.topic)
            .and_then(|name| name.strip_prefix('_'))
            .unwrap_or(name);
        let count = match name {
            "wood" | "stone" | "iron" => common_material,
            "plank" | "brick" | "steel" | "diamond" => rare_material,
            "beef" | "crab" | "poultry" | "venison" | "wheat" => common_food,
            "supermeat" => rare_food,
            _ => 0,
        };
        if count > 0 {
            ctx.save["current"]["effect"]["shopStockAdd"][id] = json!(count);
        }
    }
    Ok(())
}

pub(super) fn refresh_band_levels(ctx: &mut Context<'_>) {
    for (tech, band, level) in [
        (2, "band_farmer", 2),
        (5, "band_tailor", 2),
        (6, "band_slaveholder", 1),
        (7, "band_urbanplanner", 1),
        (8, "band_tailor", 3),
        (9, "band_farmer", 3),
        (10, "band_nomadic", 2),
        (11, "band_merchant", 2),
        (13, "band_slaveholder", 2),
        (14, "band_merchant", 3),
        (15, "band_slaveholder", 3),
        (17, "band_urbanplanner", 2),
        (18, "band_nomadic", 3),
        (19, "band_urbanplanner", 3),
    ] {
        let current = number(&ctx.save["band"][band]["level"]);
        if (level == 1 || current > 0)
            && current < level
            && has_tech(ctx, &format!("tech_initial_{tech}"))
        {
            ctx.save["band"][band]["level"] = json!(level);
        }
    }
}

pub(super) fn apply_band(ctx: &mut Context<'_>, band: &str, level: i64) -> Result<()> {
    match band {
        "band_farmer" => {
            if level >= 3 {
                grant_initial(ctx, "relic_13", 1)?;
            }
        }
        "band_merchant" => {
            grant_initial(ctx, "gold", 30)?;
            if level >= 2 {
                let value = &mut ctx.save["current"]["effect"]["shopDiscountRate"];
                *value = json!(number(value) + 10);
            }
            if level >= 3 {
                for (id, _) in rows(&ctx.data["shopSellData"])? {
                    if ctx.items[id]["itemType"] == "BUILDINGMAT" {
                        ctx.save["current"]["effect"]["sellPrice"][id] = json!(3);
                    }
                }
            }
        }
        "band_nomadic" => {
            rune(ctx, "sandbox_v3_talent_29")?;
            if level >= 2 {
                grant_initial(ctx, "tactical_11", 2)?;
            }
            if level >= 3 {
                grant_initial(ctx, "building_producer_12", 1)?;
            }
        }
        "band_tailor" => {
            grant_initial(ctx, "recipe_process_3", 1)?;
            if level >= 3 {
                grant_initial(ctx, "relic_15", 1)?;
            }
        }
        "band_slaveholder" => {
            if level >= 2 {
                grant_initial(ctx, "diamond", level - 1)?;
            }
        }
        "band_urbanplanner" => {
            rune(
                ctx,
                if level >= 2 {
                    "sandbox_v3_talent_37"
                } else {
                    "sandbox_v3_talent_36"
                },
            )?;
            if level >= 2 {
                grant_initial(ctx, "recipe_aesthetics_2", 1)?;
            }
            if level >= 3 {
                let id = string(&ctx.data["gameConst"], "aestheticsRewardItem")?;
                ctx.save["current"]["effect"]["gapGainItem"][id] = json!(5);
            }
        }
        _ => {}
    }
    Ok(())
}
