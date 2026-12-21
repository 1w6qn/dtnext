use super::super::{
    array_mut, change_item, item_count, material_costs, members, number, record_crafted,
    spend_items, string, values, Context,
};
use anyhow::{bail, ensure, Context as _, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const FULL_HP: i64 = 10_000;

pub(in crate::game_modes::sandbox_v2) fn construct(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let id = string(req, "nodeId")?;
    let world = if ctx.save["status"]["isRift"].as_bool() == Some(true) {
        "rift"
    } else {
        "main"
    };
    let kind = ctx.node_type(&ctx.save[world]["map"]["node"][id])
        .context("unknown sandbox V2 construction node")?
        .to_owned();
    match kind.as_str() {
        "HOME" => {}
        "HOME_OUTPOST" => ensure!(
            ctx.save["base"]["outpostUnlock"].as_bool() == Some(true),
            "sandbox V2 outpost construction is locked"
        ),
        "HOME_PORTABLE" | "HOME_PORTABLE_RIFT" => ensure!(
            ctx.save["base"]["portableUnlock"].as_bool() == Some(true),
            "sandbox V2 portable construction is locked"
        ),
        _ => bail!("node does not support sandbox V2 construction"),
    }
    let home = kind == "HOME";
    let mut stage = ctx.save[world]["stage"]["node"][id].clone();
    ensure!(
        stage.is_object(),
        "sandbox V2 construction stage is unavailable"
    );
    let ops = req["operation"]
        .as_array()
        .context("missing sandbox V2 construction operations")?;
    for op in ops {
        execute(ctx, &mut stage, op, home)?;
    }
    if let Some(animals) = req.get("catchedAnimals").filter(|value| !value.is_null()) {
        let animals = animals
            .as_object()
            .context("invalid sandbox V2 livestock assignment")?;
        if home {
            assign_animals(ctx, &mut stage, animals)?;
        } else {
            ensure!(
                animals.is_empty(),
                "sandbox V2 livestock is kept in the main base"
            );
        }
    }
    record_achievements(ctx, &stage, &kind);
    ctx.save[world]["stage"]["node"][id] = stage;
    refresh_building_runes(ctx);
    refresh_alchemy(ctx);
    super::refresh_upgrade_progress(ctx)?;
    Ok(json!({}))
}

fn record_achievements(ctx: &mut Context<'_>, stage: &Value, kind: &str) {
    use super::super::achievement::record;

    let buildings = || values(&stage["building"]).filter(|building| health(building) > 0);
    if kind == "HOME_OUTPOST" {
        record(ctx, "achieve_2_7", buildings().count() as i64, 20);
    } else if kind == "HOME_PORTABLE_RIFT" {
        record(ctx, "achieve_2_6", buildings().count() as i64, 20);
    } else if kind == "HOME" {
        let mut farms = 0;
        let mut spectacular = 0;
        for building in buildings() {
            let id = building["key"].as_str().unwrap_or_default();
            let row = &ctx.data["itemTrapData"][id];
            farms += i64::from(row["trapId"].as_str() == Some("trap_456_xbfarmm"));
            spectacular += i64::from(
                ctx.package.enum_text("enum__Torappu_SandboxV2ItemTrapTag", &row["itemTag"])
                    == Some("SPECTACLE"),
            );
        }
        record(ctx, "achieve_2_3", farms, 8);
        record(ctx, "achieve_2_5", spectacular, 1);
        let mut ordinary = 0;
        let mut rare = 0;
        for room in values(&stage["animal"]) {
            let room_id = number(&room["room"]);
            let pos = json!([room_id / 10_000, room_id % 10_000]);
            let count: i64 = values(&room["enemy"])
                .map(|entry| number(&entry["count"]))
                .sum();
            let Some(id) = buildings()
                .find(|building| building["pos"] == pos)
                .and_then(|building| building["key"].as_str())
            else {
                continue;
            };
            let trap = &ctx.data["itemTrapData"][id]["trapId"];
            let cfg = &ctx.data["basicConst"];
            if *trap == cfg["rareFenceId"] {
                rare += count;
            } else if *trap == cfg["fenceId"] {
                ordinary += count;
            }
        }
        record(ctx, "achieve_2_4", ordinary, 1);
        record(ctx, "achieve_2_23", ordinary, 10);
        record(ctx, "achieve_2_24", rare, 4);
    }
}

fn execute(ctx: &mut Context<'_>, stage: &mut Value, op: &Value, home: bool) -> Result<()> {
    let action = number(&op["type"]);
    if action == 5 {
        repair_all(ctx, stage, home)?;
        return Ok(());
    }
    if action == 6 {
        return Ok(()); // The final room assignments describe the animals moved by these operations.
    }
    let position = coordinates(&op["pos"]).context("missing sandbox V2 building coordinates")?;
    let position = json!(position);
    let slot = values(&stage["building"]).position(|building| building["pos"] == position);
    let gold = string(&ctx.data["basicConst"], "goldItemId")?;
    match action {
        1 => {
            let id = string(op, "buildingId")?;
            let dir = number(&op["dir"]);
            let info = &ctx.data["itemTrapData"][id];
            let trap = ctx.trap_type(info);
            ensure!(
                trap == Some("BATTLE") || (home && trap == Some("FUNCTION")),
                "invalid sandbox V2 building for this node"
            );
            ensure!(
                (0..=3).contains(&dir),
                "invalid sandbox V2 building direction"
            );
            ensure!(
                !values(&stage["base"])
                    .chain(values(&stage["port"]))
                    .chain(values(&stage["trap"]))
                    .any(|unit| unit["pos"] == position),
                "sandbox V2 construction tile is occupied"
            );
            if let Some(slot) = slot {
                ensure!(
                    stage["building"][slot]["key"].as_str() == Some(id),
                    "sandbox V2 construction tile is occupied"
                );
                stage["building"][slot]["dir"] = json!(dir);
            } else {
                enforce_limit(ctx, stage, id)?;
                change_item(ctx, id, -1)?;
                array_mut(&mut stage["building"])
                    .push(json!({"key":id,"pos":position,"hpRatio":FULL_HP,"dir":dir}));
            }
        }
        2 => {
            let slot = slot.context("sandbox V2 upgrade has no building")?;
            let building = &mut stage["building"][slot];
            let id = string(building, "key")?;
            let recipe = &ctx.data["craftItemData"][id];
            let next = string(&ctx.data["itemTrapData"][id], "updatedItemId")?;
            ensure!(
                ctx.save["build"]["book"][next].is_number(),
                "sandbox V2 upgraded building recipe is locked"
            );
            let mut costs = material_costs(&recipe["upgradeItems"], 1)?;
            let cost = repair_cost(ctx, building, number(&recipe["repairCost"]));
            *costs.entry(gold).or_default() += cost;
            spend_items(ctx, &costs)?;
            record_crafted(ctx, next, 1)?;
            building["key"] = json!(next);
            building["hpRatio"] = json!(FULL_HP);
        }
        3 => {
            let slot = slot.context("sandbox V2 withdrawal has no building")?;
            let building = array_mut(&mut stage["building"]).remove(slot);
            let id = string(&building, "key")?;
            refund_materials(ctx, id, health(&building))?;
        }
        4 => {
            let building = if let Some(slot) = slot {
                &mut stage["building"][slot]
            } else {
                repair_targets(stage)
                    .find(|target| target["pos"] == position)
                    .context("sandbox V2 repair has no building")?
            };
            let cost = repair_cost(ctx, building, full_repair_cost(ctx, building, home));
            change_item(ctx, gold, -cost)?;
            building["hpRatio"] = json!(FULL_HP);
        }
        _ => bail!("unknown sandbox V2 construction operation"),
    }
    Ok(())
}

fn coordinates(value: &Value) -> Option<[i64; 2]> {
    let (row, col) = if value.is_array() {
        (value[0].as_i64()?, value[1].as_i64()?)
    } else {
        (value["row"].as_i64()?, value["col"].as_i64()?)
    };
    ((0..100).contains(&row) && (0..100).contains(&col)).then_some([row, col])
}

fn enforce_limit(ctx: &Context<'_>, stage: &Value, id: &str) -> Result<()> {
    let trap = string(&ctx.data["itemTrapData"][id], "trapId")?;
    if let Some(limit) = ctx.save["base"]["trapLimit"][trap].as_i64() {
        let count = values(&stage["building"])
            .filter(|building| {
                let id = building["key"].as_str().unwrap_or_default();
                ctx.data["itemTrapData"][id]["trapId"].as_str() == Some(trap)
            })
            .count();
        ensure!((count as i64) < limit, "sandbox V2 structure limit reached");
    }
    Ok(())
}

fn health(building: &Value) -> i64 {
    number(&building["hpRatio"]).clamp(0, FULL_HP)
}

fn repair_cost(ctx: &Context<'_>, building: &Value, full: i64) -> i64 {
    let discount = number(&ctx.save["base"]["repairDiscount"]).clamp(0, 100);
    (full * (FULL_HP - health(building)) * (100 - discount) + FULL_HP * 100 - 1) / (FULL_HP * 100)
}

fn full_repair_cost(ctx: &Context<'_>, building: &Value, home: bool) -> i64 {
    let config = &ctx.data["basicConst"];
    let id = building["key"].as_str().unwrap_or_default();
    let base = &ctx.data["gameConst"];
    if base["baseTrapId"].as_str() == Some(id) || base["portableTrapId"].as_str() == Some(id) {
        let level = number(&ctx.save["base"]["baseLv"]);
        let row =
            values(&ctx.data["baseUpdate"]).find(|row| row["baseLevel"].as_i64() == Some(level));
        let field = if home {
            "repairCost"
        } else {
            "portableRepairCost"
        };
        return row.and_then(|row| row[field].as_i64()).unwrap_or_else(|| {
            number(
                &config[if home {
                    "baseRepairCost"
                } else {
                    "portRepairCost"
                }],
            )
        });
    }
    number(&ctx.data["craftItemData"][id]["repairCost"])
}

fn repair_targets(stage: &mut Value) -> impl Iterator<Item = &mut Value> {
    stage
        .as_object_mut()
        .into_iter()
        .flatten()
        .filter(|(key, _)| matches!(key.as_str(), "building" | "base" | "port"))
        .flat_map(|(_, buildings)| buildings.as_array_mut().into_iter().flatten())
}

fn repair_all(ctx: &mut Context<'_>, stage: &mut Value, home: bool) -> Result<()> {
    let cost: i64 = repair_targets(stage)
        .map(|building| repair_cost(ctx, building, full_repair_cost(ctx, building, home)))
        .sum();
    change_item(ctx, string(&ctx.data["basicConst"], "goldItemId")?, -cost)?;
    for building in repair_targets(stage) {
        building["hpRatio"] = json!(FULL_HP);
    }
    Ok(())
}

fn refund_materials(ctx: &mut Context<'_>, id: &str, hp: i64) -> Result<()> {
    let recipe = &ctx.data["craftItemData"][id];
    let ratio = number(&recipe["withdrawRatio"]);
    for (material, amount) in members(&recipe["materialItems"]) {
        let refund = number(amount) * ratio * hp / (100 * FULL_HP);
        if refund > 0 {
            change_item(ctx, material, refund)?;
        }
    }
    Ok(())
}

fn assign_animals(
    ctx: &mut Context<'_>,
    stage: &mut Value,
    rooms: &serde_json::Map<String, Value>,
) -> Result<()> {
    let mut stock = BTreeMap::<String, i64>::new();
    for room in values(&stage["animal"]) {
        for animal in values(&room["enemy"]) {
            let id = string(animal, "id")?;
            *stock.entry(id.to_owned()).or_default() += number(&animal["count"]);
        }
    }
    let mut next = Vec::new();
    for (room, animals) in rooms {
        let room: i64 = room.parse().context("invalid sandbox V2 livestock room")?;
        let pos = json!([room / 10_000, room % 10_000]);
        let building = values(&stage["building"])
            .find(|building| building["pos"] == pos)
            .context("sandbox V2 livestock room has no fence")?;
        let trap = string(
            &ctx.data["itemTrapData"][string(building, "key")?],
            "trapId",
        )?;
        let basic = &ctx.data["basicConst"];
        let rare = basic["rareFenceId"].as_str() == Some(trap);
        ensure!(
            rare || basic["fenceId"].as_str() == Some(trap),
            "invalid sandbox V2 livestock fence"
        );
        let cap = number(
            &basic[if rare {
                "unitRareFenceLimit"
            } else {
                "unitFenceLimit"
            }],
        );
        let mut used = 0;
        let mut enemy = Vec::new();
        let animals = animals
            .as_object()
            .context("invalid sandbox V2 livestock list")?;
        for (id, count) in animals {
            let count = count
                .as_i64()
                .filter(|count| (1..=cap).contains(count))
                .context("invalid sandbox V2 livestock amount")?;
            let row = members(&ctx.data["livestockProduceData"])
                .map(|(_, row)| row)
                .find(|row| {
                    row["livestockItemId"].as_str() == Some(id)
                        || row["shinyLivestockItemId"].as_str() == Some(id)
                })
                .context("unknown sandbox V2 livestock")?;
            ensure!(
                rare || row["targetFenceId"].as_str() == Some(trap),
                "sandbox V2 livestock requires a larger fence"
            );
            used += count;
            ensure!(used <= cap, "sandbox V2 livestock fence is full");
            *stock.entry(id.to_owned()).or_default() -= count;
            enemy.push(json!({"id":id,"count":count}));
        }
        if !enemy.is_empty() {
            next.push(json!({"room":room,"enemy":enemy}));
        }
    }
    for (id, difference) in &stock {
        ensure!(
            *difference >= 0 || item_count(ctx, id)? >= -*difference,
            "insufficient sandbox V2 livestock"
        );
    }
    for (id, difference) in stock {
        change_item(ctx, &id, difference)?;
    }
    stage["animal"] = json!(next);
    Ok(())
}

pub(in crate::game_modes::sandbox_v2) fn refresh_alchemy(ctx: &mut Context<'_>) {
    let max_level = values(&super::home_stage(ctx)["building"])
        .filter_map(|building| {
            if health(building) == 0 {
                return None;
            }
            let row = &ctx.data["itemTrapData"][building["key"].as_str()?];
            (row["trapId"].as_str() == Some("trap_431_xbgldn"))
                .then(|| number(&row["buildingLevel"]) + 1)
        })
        .max()
        .unwrap_or_default();
    let unlocked = members(&ctx.data["alchemyRecipeData"])
        .filter(|(_, recipe)| number(&recipe["recipeLevel"]) <= max_level)
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    ctx.save["bank"]["book"] = json!(unlocked);
}

pub(in crate::game_modes::sandbox_v2) fn refresh_building_runes(ctx: &mut Context<'_>) {
    let trap_data = &ctx.data["itemTrapData"];
    let controlled: BTreeSet<_> = members(trap_data)
        .filter(|(_, row)| ctx.trap_type(row) == Some("FUNCTION"))
        .filter_map(|(_, row)| row["buffId"].as_str())
        .collect();
    let active: Vec<_> = values(&super::home_stage(ctx)["building"])
        .filter(|building| health(building) > 0)
        .filter_map(|building| trap_data[building["key"].as_str()?]["buffId"].as_str())
        .filter(|rune| controlled.contains(rune))
        .map(|rune| json!(rune))
        .collect();
    let global = array_mut(&mut ctx.save["buff"]["rune"]["global"]);
    global.retain(|rune| !rune.as_str().is_some_and(|rune| controlled.contains(rune)));
    global.extend(active);
}
