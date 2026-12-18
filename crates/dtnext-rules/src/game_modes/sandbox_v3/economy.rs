use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context as _, Result};
use serde_json::{json, Value};

use super::{base_layout, list, Action, BagSlot, Context, INIT_GAP, ITEM_TYPE_ENUM, NORM_GAP};

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, request: &Value) -> Result<Value> {
    match action {
        Action::HomeEnter => Ok(json!({})),
        Action::HomeSave => home_save(ctx, request),
        Action::HomeUpgrade => home_upgrade(ctx),
        Action::HomeShopBuy => home_buy(ctx, request),
        Action::HomeShopSell => sell(ctx, request, true),
        Action::ProductionRefresh => {
            sync_base(ctx)?;
            ensure!(
                on(&ctx.save["base"]["production"]["unlock"]),
                "基地生产尚未解锁"
            );
            ctx.save["base"]["production"]["refreshTs"] = json!(ctx.now);
            Ok(json!({}))
        }
        Action::ProductionHarvest => harvest(ctx),
        Action::ShopBuy => shop_buy(ctx, request),
        Action::ShopSell => sell(ctx, request, false),
        Action::ShopRefresh => shop_refresh(ctx),
        Action::ShopBuyRecruit => buy_recruit(ctx),
        Action::EatFood => eat_food(ctx, request),
        _ => bail!("未知的重启锚点建设操作"),
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn entries(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
}

fn number(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or_default()
}

fn decimal(value: &Value) -> f64 {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or_default()
}

fn on(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| number(value) != 0)
}

fn name<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .with_context(|| format!("缺少 {key}"))
}

fn count(value: &Value) -> Result<i64> {
    let count = value["count"].as_i64().context("缺少物品数量")?;
    ensure!((1..=i32::MAX as i64).contains(&count), "物品数量超出范围");
    Ok(count)
}

fn multiply(amount: i64, count: i64) -> Result<i64> {
    amount.checked_mul(count).context("物品数量超出范围")
}

fn change(items: &mut Value, id: &str, delta: i64) -> Result<()> {
    let next = number(&items[id])
        .checked_add(delta)
        .context("物品数量超出范围")?;
    ensure!(next >= 0, "物品不足：{id}");
    ensure!(next <= i32::MAX as i64, "物品数量超出范围：{id}");
    items[id] = json!(next);
    Ok(())
}

fn insert_unique(list: &mut Value, id: &str) -> Result<()> {
    if list.is_null() {
        *list = json!([]);
    }
    let list = list.as_array_mut().context("无效的重启锚点物品列表")?;
    if !list.iter().any(|value| value.as_str() == Some(id)) {
        list.push(json!(id));
    }
    Ok(())
}

fn coin_id<'a>(data: &'a Value, coin_type: &Value) -> Result<&'a str> {
    entries(&data["shopCoinTypeData"])
        .find(|(key, value)| {
            *key == coin_type.as_str().unwrap_or("")
                || value["coinTye"].as_i64() == coin_type.as_i64() && coin_type.is_number()
        })
        .and_then(|(_, value)| value["itemId"].as_str())
        .context("未知的重启锚点商店币种")
}

fn item_type(ctx: &Context<'_>, id: &str) -> Option<i64> {
    let item = &ctx.items[id];
    item["itemTypeValue"]
        .as_i64()
        .or_else(|| item["itemType"].as_i64())
        .or_else(|| ctx.data["itemExtraData"][id]["itemType"].as_i64())
        .or_else(|| {
            let label = item["itemType"].as_str()?;
            (0..=28).find(|&value| {
                ctx.package
                    .enum_name(ITEM_TYPE_ENUM, value)
                    == Some(label)
            })
        })
}

fn passed(save: &Value, node: &str) -> bool {
    number(&save["map"]["node"][node]["state"]) == 2
}

fn good_available(ctx: &Context<'_>, id: &str) -> bool {
    let description = ctx.data["baseShopGoodExtraData"][id]["unlockDesc"]
        .as_str()
        .unwrap_or_default();
    if let Some(code) = description.strip_prefix("通关") {
        return entries(&ctx.data["mainMapData"]["nodes"]).any(|(id, node)| {
            ctx.data["stageData"][node["stageId"].as_str().unwrap_or_default()]["code"].as_str()
                == Some(code)
                && passed(&ctx.save, id)
        });
    }
    if let Some(level) = description.strip_prefix("基地等级") {
        return level
            .parse::<i64>()
            .is_ok_and(|level| number(&ctx.save["base"]["level"]) >= level);
    }
    if let Some(goal) = description
        .strip_prefix("完成")
        .and_then(|s| s.strip_suffix("个成就"))
    {
        return goal.parse::<usize>().is_ok_and(|goal| {
            rows(&ctx.save["collect"]["complete"]["achievement"]).count() >= goal
        });
    }
    description.is_empty()
}

fn home_buy(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    let id = name(request, "goodId")?;
    let count = count(request)?;
    let good = ctx.data["baseShopGoodData"]
        .get(id)
        .context("未知的基地商品")?;
    ensure!(good_available(ctx, id), "基地商品尚未解锁");
    let item = name(good, "itemId")?;
    let ty = item_type(ctx, item).context("未知的基地商品物品")?;
    let purchased = number(&ctx.save["base"]["shop"]["good"][id]["count"]);
    let next_count = purchased.checked_add(count).context("购买数量超出范围")?;
    ensure!(next_count <= i32::MAX as i64, "购买数量超出范围");
    let stock = number(&good["stock"]);
    ensure!(stock < 0 || next_count <= stock, "基地商品库存不足");
    let cost = multiply(number(&good["value"]), count)?;
    let gain = multiply(number(&good["count"]), count)?;
    ensure!(gain > 0, "基地商品数量配置无效");
    ensure!(ty != 23 || count == 1, "食谱只能购买一份");
    ensure!(
        ty != 23 || !rows(&ctx.save["inventory"]["cookbook"]).any(|value| value == item),
        "食谱已解锁"
    );
    let coin = coin_id(ctx.data, &good["coinType"])?;
    change(&mut ctx.save["inventory"]["coin"], coin, -cost)?;
    if ty == 23 {
        insert_unique(&mut ctx.save["inventory"]["cookbook"], item)?;
    } else {
        change(&mut ctx.save["inventory"]["trap"], item, gain)?;
    }
    ctx.save["base"]["shop"]["good"][id]["count"] = json!(next_count);
    Ok(json!({"items":[{"id":item,"count":gain}]}))
}

fn rest(ctx: &Context<'_>) -> Result<()> {
    ensure!(
        matches!(
            ctx.save["current"]["state"].as_i64(),
            Some(INIT_GAP | NORM_GAP)
        ),
        "当前不在建设休整期"
    );
    Ok(())
}

fn sell(ctx: &mut Context<'_>, request: &Value, home: bool) -> Result<Value> {
    if !home {
        rest(ctx)?;
    }
    let item = name(request, "itemId")?;
    let count = count(request)?;
    let table = if home {
        "baseShopSellData"
    } else {
        "shopSellData"
    };
    let row = ctx.data[table].get(item).context("该物品不可出售")?;
    let unit = number(&row["countInUnit"]);
    ensure!(unit > 0 && count % unit == 0, "物品数量不符合出售单位");
    let coin = coin_id(ctx.data, &row["sellCoinType"])?;
    let price = if home {
        number(&row["sellVal"])
    } else {
        ctx.save["current"]["shop"]["sellPrice"][item]
            .as_i64()
            .unwrap_or_else(|| number(&row["sellVal"]))
    };
    let gain = multiply(price, count / unit)?;
    let slot = if home {
        BagSlot::Trap
    } else {
        BagSlot::for_shop(ctx.package, item_type(ctx, item).context("未知的外勤物品")?)
    };
    let bucket = slot.key();
    let state = if home {
        &mut ctx.save["inventory"]
    } else {
        &mut ctx.save["current"]["bag"]
    };
    if slot.is_collection() {
        ensure!(count == 1, "此物品只能出售一份");
        let list = state[bucket].as_array_mut().context("物品不足")?;
        let index = list
            .iter()
            .position(|value| value == item)
            .context("物品不足")?;
        list.remove(index);
    } else {
        change(&mut state[bucket], item, -count)?;
    }
    let before = number(&state["coin"][coin]);
    change(&mut state["coin"], coin, gain)?;
    let credited = if home {
        cap_base_coin(ctx, coin);
        number(&ctx.save["inventory"]["coin"][coin])
            .saturating_sub(before)
            .max(0)
    } else {
        gain
    };
    Ok(json!({"items":[{"id":coin,"count":credited}]}))
}

fn level_row<'a>(ctx: &Context<'a>, level: i64) -> Option<&'a Value> {
    rows(&ctx.data["basementUpdateDatas"]).find(|row| number(&row["baseLevel"]) == level)
}

fn base_progress(data: &Value, save: &Value, level: &Value) -> Result<Vec<[i64; 2]>> {
    rows(&level["conditions"])
        .map(|cond| {
            let param = &cond["param"];
            match name(cond, "limitCond")? {
                "BaseHasTrap" => {
                    let building = param[1].as_str().context("基地升级条件缺少建筑")?;
                    let family = trap_config(data, building).and_then(|row| row["trapId"].as_str());
                    let owned = entries(&save["base"]["building"])
                        .filter(|(id, _)| {
                            *id == building
                                || family.is_some_and(|family| {
                                    trap_config(data, id).and_then(|row| row["trapId"].as_str())
                                        == Some(family)
                                })
                        })
                        .map(|(_, placements)| rows(placements).count() as i64)
                        .sum();
                    Ok([owned, number(&param[0])])
                }
                "BaseRating" => Ok([number(&save["base"]["score"]), number(&param[0])]),
                "FinishNode" => {
                    let node = param[0].as_str().context("基地升级条件缺少节点")?;
                    Ok([i64::from(passed(save, node)), 1])
                }
                condition => bail!("未知的基地升级条件：{condition}"),
            }
        })
        .collect()
}

fn home_upgrade(ctx: &mut Context<'_>) -> Result<Value> {
    sync_base(ctx)?;
    let next = number(&ctx.save["base"]["level"]) + 1;
    let row = level_row(ctx, next).context("基地已达到最高等级")?.clone();
    let progress = base_progress(ctx.data, &ctx.save, &row)?;
    ensure!(
        progress.iter().all(|[current, goal]| current >= goal),
        "基地升级条件未达成"
    );
    let mut grants = Vec::new();
    for reward in rows(&row["rewards"]) {
        let item = name(reward, "id")?;
        let ty = reward["type"]
            .as_str()
            .or_else(|| {
                ctx.package
                    .enum_name(dtnext_rules_core::reward::ITEM_TYPE_ENUM, number(&reward["type"]))
            })
            .context("基地升级奖励类型无效")?;
        let amount = number(&reward["count"]);
        grants.push((item, ty, amount));
    }
    for (id, cost) in entries(&row["items"]) {
        let cost = if next == 2 && cost.as_str() == Some("HIGHER_PRIORITY") {
            // The local JSON converter confuses the numeric cost with an unrelated enum.
            2_000
        } else {
            cost.as_i64()
                .or_else(|| cost.as_str()?.parse().ok())
                .context("基地升级消耗配置无效")?
        };
        change(&mut ctx.save["inventory"]["coin"], id, -cost)?;
    }
    ctx.save["base"]["level"] = json!(next);
    if let Some(wonder) = row["wonderId"].as_str().filter(|id| !id.is_empty()) {
        insert_unique(&mut ctx.save["base"]["wonder"], wonder)?;
    }
    let mut items = Vec::new();
    for (id, ty, count) in grants {
        dtnext_rules_core::item::grant(ctx.player, Some(ctx.package), ctx.now, id, ty, count)?;
        items.push(json!({"id":id,"type":ty,"count":count}));
    }
    Ok(json!({"items":items}))
}

fn position(value: &Value) -> Result<[i64; 2]> {
    let coords = value.as_array().context("缺少基地坐标")?;
    ensure!(coords.len() == 2, "基地坐标无效");
    let x = coords[0].as_i64().context("基地坐标无效")?;
    let y = coords[1].as_i64().context("基地坐标无效")?;
    ensure!(
        (-64..=64).contains(&x) && (-64..=64).contains(&y),
        "基地坐标超出范围"
    );
    Ok([x, y])
}

fn find_building(building: &Value, pos: &Value) -> Option<(String, usize)> {
    entries(building).find_map(|(id, list)| {
        rows(list)
            .position(|placed| &placed["pos"] == pos)
            .map(|index| (id.to_owned(), index))
    })
}

fn trap_config<'a>(data: &'a Value, item: &str) -> Option<&'a Value> {
    let id = data["itemExtraData"][item]["trapCfgId"].as_str()?;
    data["baseTrapData"].get(id)
}

fn remove_building(ctx: &mut Context<'_>, item: &str, index: usize) -> Result<Value> {
    let building = ctx.save["base"]["building"]
        .as_object_mut()
        .context("基地建筑不存在")?;
    let list = building[item].as_array_mut().context("基地建筑不存在")?;
    let placement = list.remove(index);
    if list.is_empty() {
        building.remove(item);
    }
    Ok(placement)
}

fn put_building(ctx: &mut Context<'_>, item: &str, placement: Value) -> Result<()> {
    let list = &mut ctx.save["base"]["building"][item];
    if list.is_null() {
        *list = json!([]);
    }
    list.as_array_mut()
        .context("基地建筑布局无效")?
        .push(placement);
    Ok(())
}

fn build_op(ctx: &mut Context<'_>, operation: &Value) -> Result<()> {
    let pos = &operation["pos"];
    position(pos)?;
    let existing = find_building(&ctx.save["base"]["building"], pos);
    let level = number(&ctx.save["base"]["level"]);
    // The client sends these BuildOperationType values in execution order.
    match operation["type"].as_i64() {
        Some(1) => {
            let item = name(operation, "itemId")?;
            let dir = operation["dir"].as_i64().context("缺少建筑朝向")?;
            ensure!((0..=3).contains(&dir), "建筑朝向无效");
            ensure!(existing.is_none(), "该坐标已有建筑");
            base_layout::validate_placement(
                ctx.data,
                &ctx.save["base"],
                item,
                position(pos)?,
                dir,
            )?;
            let trap = trap_config(ctx.data, item).context("未知的基地建筑")?;
            let trap_id = name(trap, "trapId")?;
            let limits = &ctx.data["baseTrapDeployMap"][trap_id];
            if !limits.is_null() {
                let allowed = rows(limits)
                    .filter(|limit| number(&limit["baseLevel"]) <= level)
                    .max_by_key(|limit| number(&limit["baseLevel"]))
                    .map_or(0, |limit| number(&limit["maxDeployCnt"]));
                let used = entries(&ctx.save["base"]["building"])
                    .filter(|(id, _)| {
                        trap_config(ctx.data, id).is_some_and(|row| row["trapId"] == trap_id)
                    })
                    .map(|(_, list)| rows(list).count() as i64)
                    .sum::<i64>();
                ensure!(used < allowed, "该建筑已达到部署上限");
            }
            change(&mut ctx.save["inventory"]["trap"], item, -1)?;
            put_building(ctx, item, json!({"pos":pos,"dir":dir}))?;
        }
        Some(2) => {
            let (item, index) = existing.context("没有可升级的建筑")?;
            let row = ctx.data["baseTrapUpgradeData"]
                .get(&item)
                .context("该建筑无法升级")?;
            let upgrade = name(row, "upgradeItemId")?;
            ensure!(
                operation["itemId"]
                    .as_str()
                    .is_none_or(|id| id == item || id == upgrade),
                "基地建筑不匹配"
            );
            ensure!(
                row["upgradeCondition"] == "BaseLevel"
                    && level >= number(&row["upgradeParamList"][0]),
                "建筑升级条件未达成"
            );
            for cost in rows(&row["costCoinList"]) {
                let coin = coin_id(ctx.data, &cost["coinType"])?;
                change(
                    &mut ctx.save["inventory"]["coin"],
                    coin,
                    -number(&cost["coinCount"]),
                )?;
            }
            let placement = remove_building(ctx, &item, index)?;
            put_building(ctx, upgrade, placement)?;
        }
        Some(3) => {
            let (item, index) = existing.context("没有可收起的建筑")?;
            ensure!(
                operation["itemId"].as_str().is_none_or(|id| id == item),
                "基地建筑不匹配"
            );
            remove_building(ctx, &item, index)?;
            change(&mut ctx.save["inventory"]["trap"], &item, 1)?;
        }
        Some(4) => {
            let cleaner = name(&ctx.data["gameConst"], "baseCleanerItemId")?;
            base_layout::validate_clean(ctx.data, &ctx.save["base"], position(pos)?)?;
            let debris = ctx.save["base"]["debris"]
                .as_array_mut()
                .context("基地清理记录无效")?;
            ensure!(
                !debris.contains(pos) && existing.is_none(),
                "该地块不可清理"
            );
            debris.push(pos.clone());
            change(&mut ctx.save["inventory"]["trap"], cleaner, -1)?;
        }
        _ => bail!("未知的基地建造操作"),
    }
    Ok(())
}

fn update_animals(ctx: &mut Context<'_>, request: &Value) -> Result<()> {
    let Some(animals) = request
        .get("catchedAnimals")
        .filter(|value| !value.is_null())
    else {
        return Ok(());
    };
    let animals = animals.as_array().context("无效的兽栏数据")?;
    ensure!(animals.len() <= 4096, "兽栏数量超出范围");
    let mut positions = BTreeSet::new();
    let known: BTreeMap<_, _> = entries(&ctx.data["buildAnimalData"])
        .filter_map(|(id, row)| Some((row["enemyId"].as_str()?, (id, on(&row["isLegend"])))))
        .collect();
    let mut totals = BTreeMap::<&str, i64>::new();
    for animal in animals {
        let pos = position(&animal["pos"])?;
        ensure!(positions.insert(pos), "同一地块的兽栏重复");
        let (building, _) = find_building(&ctx.save["base"]["building"], &animal["pos"])
            .context("该地块没有兽栏")?;
        let enemy = animal["enemy"].as_object().context("无效的兽栏动物")?;
        let trap_id = trap_config(ctx.data, &building).and_then(|trap| trap["trapId"].as_str());
        let large = trap_id == Some("trap_603_xb2ofnc2");
        ensure!(
            enemy.is_empty() || large || trap_id == Some("trap_602_xb2ofnc"),
            "该地块没有兽栏"
        );
        for (id, count) in enemy {
            let (item, legend) = *known.get(id.as_str()).context("未知的基地动物")?;
            let count = count
                .as_i64()
                .filter(|count| (0..=64).contains(count))
                .context("无效的基地动物数量")?;
            ensure!(count == 0 || !legend || large, "大型野生动物需要大型兽栏");
            *totals.entry(item).or_default() += count;
        }
    }
    for (item, data) in entries(&ctx.data["buildAnimalData"]) {
        let enemy = name(data, "enemyId")?;
        let old = rows(&ctx.save["base"]["animal"])
            .map(|pen| number(&pen["enemy"][enemy]))
            .sum::<i64>();
        let new = totals.get(item).copied().unwrap_or_default();
        if old != new {
            change(&mut ctx.save["inventory"]["trap"], item, old - new)?;
        }
    }
    ctx.save["base"]["animal"] = json!(animals);
    Ok(())
}

fn home_save(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    let operations = request["operation"]
        .as_array()
        .context("缺少基地建造操作")?;
    ensure!(operations.len() <= 4096, "基地建造操作过多");
    let min_level = number(&ctx.data["gameConst"]["basementMapUnlockLevel"]);
    ensure!(
        operations.is_empty() || number(&ctx.save["base"]["level"]) >= min_level,
        "基地建设尚未解锁"
    );
    for operation in operations {
        build_op(ctx, operation)?;
    }
    update_animals(ctx, request)?;
    for output in rows(&request["npcOutput"]) {
        let id = name(output, "npcId")?;
        let npc = ctx.data["npcData"].get(id).context("未知的基地访客")?;
        let home = name(&ctx.data["gameConst"], "basementNodeId")?;
        let projected = rows(&ctx.save["npc"]["base"]["trap"])
            .chain(rows(&ctx.save["npc"]["normal"][home]))
            .any(|entry| entry["id"] == id && on(&entry["enable"]));
        ensure!(projected, "无效的基地访客");
        ensure!(
            output["dialogue"]
                .as_i64()
                .is_some_and(|dialogue| { npc["dialogIds"][dialogue.to_string()].is_string() })
                && matches!(output["isFinished"].as_i64(), Some(0 | 1)),
            "无效的访客对话结果"
        );
        ctx.private["homeNpc"][id] = output.clone();
    }
    Ok(json!({}))
}

struct Placement<'a> {
    pos: [i64; 2],
    dir: i64,
    trap: &'a Value,
    transfer: &'a Value,
    footprint: Vec<[i64; 2]>,
}

fn placements<'a>(save: &Value, data: &'a Value) -> Vec<Placement<'a>> {
    entries(&save["base"]["building"])
        .filter(|(id, _)| !base_layout::is_derived(data, id))
        .filter_map(|(id, buildings)| Some((id, buildings, trap_config(data, id)?)))
        .flat_map(|(id, buildings, trap)| {
            rows(buildings).filter_map(move |building| {
                let pos = position(&building["pos"]).ok()?;
                let dir = number(&building["dir"]);
                Some(Placement {
                    pos,
                    dir,
                    trap,
                    transfer: &data["electricTransferData"][id],
                    footprint: base_layout::footprint(data, id, pos, dir)
                        .into_iter()
                        .collect(),
                })
            })
        })
        .collect()
}

fn base_score(ctx: &Context<'_>, buildings: &[Placement<'_>], layout: &base_layout::Layout) -> i64 {
    let score = &ctx.data["buildScoreData"];
    let base = &ctx.save["base"];
    let mut total = buildings
        .iter()
        .map(|item| number(&item.trap["buildScore"]))
        .sum::<i64>();
    total += rows(&base["wonder"])
        .filter_map(Value::as_str)
        .map(|id| number(&score[id]["buildScore"]))
        .sum::<i64>();
    total += rows(&ctx.save["npc"]["base"]["trap"])
        .filter(|npc| on(&npc["enable"]))
        .filter_map(|npc| npc["id"].as_str())
        .chain(rows(&ctx.save["npc"]["base"]["enemy"]).filter_map(Value::as_str))
        .map(|id| number(&score[id]["buildScore"]))
        .sum::<i64>();
    total +=
        rows(&base["debris"]).count() as i64 * number(&score["trap_594_xb2ostn"]["buildScore"]);
    total += entries(&ctx.data["buildAnimalData"])
        .filter_map(|(id, row)| {
            let enemy = row["enemyId"].as_str()?;
            let usage = ctx.items[id]["itemUsage"].as_str()?;
            let (_, amount) = usage.split_once("为基地提供")?;
            let (amount, _) = amount.split_once("建造评分")?;
            let bonus: i64 = amount.parse().ok()?;
            let kept: i64 = rows(&base["animal"])
                .map(|pen| number(&pen["enemy"][enemy]).max(0))
                .sum();
            Some(bonus * kept)
        })
        .sum::<i64>();
    total + layout.derived_score() + layout.placement_score()
}

fn in_range(from: &Placement<'_>, to: &Placement<'_>) -> bool {
    let range = &from.transfer["attackRangeData"];
    let rotation = (from.dir - number(&range["direction"])).rem_euclid(4);
    rows(&range["grids"]).any(|grid| {
        let row = number(&grid["row"]);
        let col = number(&grid["col"]);
        let [row, col] = match rotation {
            1 => [col, -row],
            2 => [-row, -col],
            3 => [-col, row],
            _ => [row, col],
        };
        to.footprint
            .contains(&[from.pos[0] + row, from.pos[1] + col])
    })
}

fn production(ctx: &Context<'_>, buildings: &[Placement<'_>]) -> (i64, Value) {
    let constants = &ctx.data["gameConst"];
    let cores: Vec<_> = buildings
        .iter()
        .filter(|item| number(&item.transfer["calType"]) == 1)
        .collect();
    if cores.is_empty() {
        let mut rate = json!({});
        if let Some(id) = constants["collectionBaseGoldId"].as_str() {
            let interval = number(&constants["collectionMinTime"]).max(1);
            rate[id] = json!(number(&constants["collectionBaseGoldCount"]) * 3600 / interval);
        }
        return (0, rate);
    }
    let supplies: Vec<_> = buildings
        .iter()
        .filter(|item| number(&item.transfer["calType"]) == 2)
        .collect();
    let amplifiers: Vec<_> = buildings
        .iter()
        .filter(|item| number(&item.transfer["calType"]) == 4)
        .collect();
    let additions = buildings.iter().filter(|item| {
        let needed = list(&item.transfer["supplyType"]);
        number(&item.transfer["calType"]) == 3
            && !needed.is_empty()
            && needed.iter().all(|kind| {
                supplies.iter().any(|supply| {
                    list(&supply.transfer["supplyType"]).contains(kind) && in_range(item, supply)
                })
            })
    });
    let power = cores
        .iter()
        .copied()
        .chain(additions)
        .map(|source| {
            let factor = amplifiers
                .iter()
                .filter(|amplifier| in_range(amplifier, source))
                .map(|amplifier| decimal(&amplifier.transfer["skillParam"]))
                .fold(1.0, f64::max);
            (decimal(&source.transfer["skillParam"]) * factor).floor() as i64
        })
        .sum::<i64>()
        .clamp(0, number(&constants["electricPowerMax"]).max(0));
    let mut conversion = BTreeMap::<&str, i64>::new();
    for core in cores {
        for (id, rate) in entries(&core.transfer["powerOutput"]) {
            *conversion.entry(id).or_default() += (decimal(rate) * 10_000.0).round() as i64;
        }
    }
    let rates: BTreeMap<_, _> = conversion
        .into_iter()
        .map(|(id, rate)| (id, power * rate / 10_000))
        .filter(|(_, rate)| *rate > 0)
        .collect();
    (power, json!(rates))
}

pub(super) fn sync_base(ctx: &mut Context<'_>) -> Result<()> {
    let level = number(&ctx.save["base"]["level"]);
    let buildings = placements(&ctx.save, ctx.data);
    let layout = base_layout::calculate(ctx.data, &ctx.save["base"]);
    let score = base_score(ctx, &buildings, &layout);
    let (power, rate) = production(ctx, &buildings);
    ctx.save["base"]["score"] = json!(score);
    ctx.private["electricPower"] = json!(power);
    if level >= number(&ctx.data["gameConst"]["basementMapUnlockLevel"]) {
        let state = &mut ctx.save["base"]["production"];
        if !on(&state["unlock"]) {
            state["unlock"] = json!(true);
            state["harvestTs"] = json!(ctx.now);
            state["refreshTs"] = json!(ctx.now);
        }
        state["rate"] = rate;
    }
    let next = level_row(ctx, level + 1)
        .map(|row| base_progress(ctx.data, &ctx.save, row))
        .transpose()?
        .unwrap_or_default();
    ctx.save["base"]["cond"] = json!(next);
    refresh_shop_goods(ctx);
    if !on(&ctx.private["energyCoreGranted"]) {
        if let Some((id, _)) = entries(&ctx.data["electricTransferData"]).find(|(_, row)| {
            number(&row["calType"]) == 1
                && decimal(
                    &row["powerOutput"][ctx.data["gameConst"]["basementGoldItemId"]
                        .as_str()
                        .unwrap_or_default()],
                ) <= 0.100_001
        }) {
            let has_core =
                |item: &str| number(&ctx.data["electricTransferData"][item]["calType"]) == 1;
            let owns_core = entries(&ctx.save["inventory"]["trap"])
                .any(|(item, count)| has_core(item) && number(count) > 0)
                || entries(&ctx.save["base"]["building"])
                    .any(|(item, list)| has_core(item) && rows(list).next().is_some());
            if owns_core || passed(&ctx.save, "sandbox_2_node_03") {
                if !owns_core {
                    change(&mut ctx.save["inventory"]["trap"], id, 1)?;
                }
                ctx.private["energyCoreGranted"] = json!(true);
            }
        }
    }
    Ok(())
}

pub(super) fn refresh_shop_goods(ctx: &mut Context<'_>) {
    for (id, _) in entries(&ctx.data["baseShopGoodData"]) {
        if good_available(ctx, id) && ctx.save["base"]["shop"]["good"][id].is_null() {
            ctx.save["base"]["shop"]["good"][id] = json!({"count":0});
        }
    }
}

fn cap_base_coin(ctx: &mut Context<'_>, id: &str) {
    let cap = number(&ctx.data["gameConst"]["baseCoinMax"]);
    if cap > 0 && number(&ctx.save["inventory"]["coin"][id]) > cap {
        ctx.save["inventory"]["coin"][id] = json!(cap);
    }
}

fn harvest(ctx: &mut Context<'_>) -> Result<Value> {
    sync_base(ctx)?;
    let production = &ctx.save["base"]["production"];
    ensure!(on(&production["unlock"]), "基地生产尚未解锁");
    let constants = &ctx.data["gameConst"];
    let start = number(&production["harvestTs"]);
    if start <= 0 {
        ctx.save["base"]["production"]["harvestTs"] = json!(ctx.now);
        return Ok(json!({}));
    }
    let elapsed = ctx
        .now
        .saturating_sub(start)
        .min(number(&constants["collectionMaxTime"]));
    if elapsed < number(&constants["collectionMinTime"]) {
        return Ok(json!({}));
    }
    let gains: Vec<_> = entries(&production["rate"])
        .map(|(id, rate)| (id.to_owned(), number(rate).saturating_mul(elapsed) / 3600))
        .filter(|(_, amount)| *amount > 0)
        .collect();
    if gains.is_empty() {
        return Ok(json!({}));
    }
    for (id, amount) in gains {
        change(&mut ctx.save["inventory"]["coin"], &id, amount)?;
        cap_base_coin(ctx, &id);
    }
    ctx.save["base"]["production"]["harvestTs"] = json!(ctx.now);
    Ok(json!({}))
}

fn rest_shop<'a>(ctx: &Context<'a>) -> Option<&'a Value> {
    let node = ctx.save["current"]["nodeId"].as_str()?;
    let stage = ctx.data["mainMapData"]["nodes"][node]["stageId"].as_str()?;
    rows(&ctx.data["stageShopListData"][stage])
        .filter(|shop| number(&shop["shopType"]) == 1)
        .min_by_key(|shop| number(&shop["priority"]))
}

fn battle_shop_exists(ctx: &Context<'_>) -> bool {
    let node = ctx.save["current"]["nodeId"].as_str().unwrap_or_default();
    let stage = ctx.data["mainMapData"]["nodes"][node]["stageId"]
        .as_str()
        .unwrap_or_default();
    rows(&ctx.data["stageShopListData"][stage]).any(|shop| number(&shop["shopType"]) == 2)
}

fn shop_rng(ctx: &Context<'_>, domain: &str, serial: i64) -> rand::rngs::StdRng {
    use rand::SeedableRng;

    let game = &ctx.save["current"]["game"];
    let seed = format!(
        "{}/{}/{serial}/{domain}",
        number(&game["openTs"]),
        number(&game["day"])
    );
    rand::rngs::StdRng::seed_from_u64(super::seed(ctx.uid, ctx.topic, number(&game["idx"]), &seed))
}

fn weighted<R: rand::Rng>(rng: &mut R, rows: &[&Value]) -> Option<usize> {
    use rand::distributions::{Distribution, WeightedIndex};

    let weights = rows.iter().map(|row| number(&row["weight"]).max(0) as u64);
    Some(WeightedIndex::new(weights).ok()?.sample(rng))
}

fn build_slots(ctx: &Context<'_>, shop: &Value, roll: i64) -> Result<Vec<Value>> {
    use rand::Rng;

    let id = name(shop, "shopId")?;
    let current = &ctx.save["current"];
    let effect = &current["effect"];
    let constants = &ctx.data["gameConst"];
    let displayed = (number(&shop["displaySlot"]) + number(&effect["shopSlotAdd"])).max(0) as usize;
    let discount_rate = (decimal(&constants["shopDiscountRate"])
        + decimal(&effect["shopDiscountRate"]) / 100.0)
        .clamp(0.0, 1.0);
    let mut rng = shop_rng(ctx, id, roll);
    let mut slots = Vec::new();
    for option in rows(&ctx.data["shopDetailData"][id]["slotDataList"]).take(displayed) {
        let pool_id = name(option, "itemPoolId")?;
        let pool = &ctx.data["shopGoodPoolData"][pool_id];
        let goods = &ctx.data["shopGoodData"];
        let candidates: Vec<_> = rows(&pool["normalItemList"])
            .filter(|row| {
                let good_id = row["goodId"].as_str().unwrap_or_default();
                let item = goods[good_id]["itemId"].as_str().unwrap_or_default();
                let kind = item_type(ctx, item).unwrap_or_default();
                let slot = BagSlot::for_shop(ctx.package, kind);
                !slot.is_collection()
                    || (!rows(&current["bag"][slot.key()]).any(|value| value == item)
                        && !slots.iter().any(|slot: &Value| slot["goodId"] == good_id))
            })
            .collect();
        let good = weighted(&mut rng, &candidates)
            .map(|index| candidates[index])
            .or_else(|| rows(&pool["guaranteeItemList"]).next())
            .or_else(|| rows(&pool["normalItemList"]).next())
            .context("休整售货部商品池为空")?;
        let good_id = name(good, "goodId")?;
        let good = goods.get(good_id).context("休整售货部商品配置不存在")?;
        let value = number(&good["value"]);
        let modifier = decimal(&option["priceModifier"]);
        let original = (value as f64 * modifier).round() as i64;
        let price = if rng.gen_bool(discount_rate) {
            let min = decimal(&constants["shopDiscountValueMin"]);
            let max = decimal(&constants["shopDiscountValueMax"]);
            let discount = if min < max {
                rng.gen_range(min..=max)
            } else {
                min
            };
            (original as f64 * discount).round() as i64
        } else {
            original
        };
        let stock = number(&good["stock"]);
        slots.push(json!({
            "goodId":good_id, "sortId":option["sortId"],
            "stock":if stock < 0 { stock } else { stock + number(&effect["shopStockAdd"][good_id]) },
            "nowPrice":price, "oriPrice":original,
        }));
    }
    Ok(slots)
}

// 内容表以浮点数存储倍数；仅接受正整数倍率，避免将 2.0 误读为零。
fn price_multiplier(value: &Value) -> Result<i64> {
    let factor = decimal(value);
    ensure!(
        factor > 0.0 && factor.fract() == 0.0 && factor <= f64::from(i32::MAX),
        "售货部价格倍率无效"
    );
    Ok(factor as i64)
}

fn refresh_price(constants: &Value, effect: &Value, roll: i64) -> Result<i64> {
    let free = number(&effect["shopRefreshFree"]).max(0);
    if roll < free {
        return Ok(0);
    }
    let rate = (100 - number(&effect["shopRefreshDiscount"])).clamp(0, 100);
    let cap = number(&constants["maxRefreshPrice"]);
    let mut price = multiply(number(&constants["refreshPrice"]), rate)? / 100;
    let factor = price_multiplier(&constants["multiplyFactor"])?;
    for _ in free..roll {
        if price == 0 || price >= cap || factor == 1 {
            break;
        }
        price = price.saturating_mul(factor).min(cap);
    }
    Ok(price)
}

pub(super) fn init_shop(ctx: &mut Context<'_>) -> Result<()> {
    let shop = rest_shop(ctx).cloned();
    let show_battle = battle_shop_exists(ctx);
    ctx.private["shopRefresh"] = json!(0);
    ctx.private["shopRecruitBought"] = json!(0);
    let mut state = json!({"shopId":"","slots":[],"recruit":{"show":false,"price":0},
        "refreshPrice":0,"sellPrice":{},"showBattleShop":show_battle});
    if let Some(shop) = shop {
        let constants = &ctx.data["gameConst"];
        let effect = &ctx.save["current"]["effect"];
        let recruit = &ctx.save["current"]["troop"];

        state["shopId"] = shop["shopId"].clone();
        state["slots"] = json!(build_slots(ctx, &shop, 0)?);
        state["refreshPrice"] = json!(refresh_price(constants, effect, 0)?);
        let show = number(&ctx.save["current"]["game"]["day"]) > 1
            && rows(&recruit["slots"]).count() + (number(&recruit["canRecruit"]).max(0) as usize)
                < number(&recruit["maxRecruit"]).max(0) as usize;
        state["recruit"] = json!({"show":show,"price":number(&constants["recruitStartPrice"])});
        let sells: BTreeMap<_, _> = entries(&ctx.data["shopSellData"])
            .map(|(id, row)| {
                (
                    id,
                    number(&row["sellVal"]) + number(&effect["sellPrice"][id]),
                )
            })
            .collect();
        state["sellPrice"] = json!(sells);
    }
    ctx.save["current"]["shop"] = state;
    Ok(())
}

fn shop_refresh(ctx: &mut Context<'_>) -> Result<Value> {
    rest(ctx)?;
    let shop = rest_shop(ctx).context("当前关卡没有休整售货部")?;
    ensure!(on(&shop["canRefresh"]), "当前售货部不可刷新");
    let roll = number(&ctx.private["shopRefresh"])
        .checked_add(1)
        .context("售货部刷新次数超出范围")?;
    let slots = build_slots(ctx, shop, roll)?;
    let constants = &ctx.data["gameConst"];
    let coin = coin_id(ctx.data, &constants["refreshCoinType"])?;
    let price = ctx.save["current"]["shop"]["refreshPrice"]
        .as_i64()
        .filter(|&amount| amount >= 0)
        .context("售货部刷新价格无效")?;
    let next_price = refresh_price(constants, &ctx.save["current"]["effect"], roll)?;
    if price > 0 {
        change(&mut ctx.save["current"]["bag"]["coin"], coin, -price)?;
    }
    ctx.private["shopRefresh"] = json!(roll);
    ctx.save["current"]["shop"]["slots"] = json!(slots);
    ctx.save["current"]["shop"]["refreshPrice"] = json!(next_price);
    Ok(json!({}))
}

fn shop_buy(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    rest(ctx)?;
    let index = request["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .context("无效的商品位置")?;
    let count = count(request)?;
    let slot = ctx.save["current"]["shop"]["slots"]
        .get(index)
        .context("售货部没有该商品")?
        .clone();
    let good = &ctx.data["shopGoodData"][name(&slot, "goodId")?];
    let stock = number(&slot["stock"]);
    ensure!(stock < 0 || stock >= count, "售货部库存不足");
    let price = multiply(number(&slot["nowPrice"]), count)?;
    let total = multiply(number(&good["count"]), count)?;
    ensure!(total > 0, "售货部商品配置无效");
    let source_item = name(good, "itemId")?;
    let mut item = source_item;
    let kind = item_type(ctx, item).context("未知的售货部物品")?;
    let random_item = matches!(kind, 20 | 21);
    if random_item {
        ensure!(total == 1, "随机物资每次只能购买一份");
        let pool = name(&ctx.data["randomItemData"][item], "poolId")?;
        let pool = &ctx.data["itemRandomPoolData"][pool];
        let slot = if kind == 20 {
            BagSlot::Relic
        } else {
            BagSlot::Recipe
        };
        let owned = &ctx.save["current"]["bag"][slot.key()];
        let candidates: Vec<_> = rows(&pool["normalItemList"])
            .filter(|row| !rows(owned).any(|id| id == &row["itemId"]))
            .collect();
        let serial = number(&ctx.private["shopPurchase"]);
        let mut rng = shop_rng(ctx, "random-item", serial);
        let draw = weighted(&mut rng, &candidates)
            .map(|index| candidates[index])
            .or_else(|| rows(&pool["guaranteeItemList"]).next())
            .context("随机物资池为空")?;
        item = name(draw, "itemId")?;
        ctx.private["shopPurchase"] =
            json!(serial.checked_add(1).context("售货部购买次数超出范围")?);
    }
    let kind = item_type(ctx, item).context("未知的售货部物品")?;
    let coin = coin_id(ctx.data, &good["coinType"])?;
    let slot = BagSlot::for_shop(ctx.package, kind);
    let bucket = slot.key();
    let bag = &mut ctx.save["current"]["bag"];
    if slot.is_collection() {
        ensure!(
            total == 1 && !rows(&bag[bucket]).any(|value| value == item),
            "该物品已获得或购买数量无效"
        );
        insert_unique(&mut bag[bucket], item)?;
    } else {
        change(&mut bag[bucket], item, total)?;
    }
    change(&mut bag["coin"], coin, -price)?;
    if stock >= 0 {
        ctx.save["current"]["shop"]["slots"][index]["stock"] = json!(stock - count);
    }
    let mut response = json!({"items":[{"id":item,"count":total}]});
    if random_item {
        response["pushMessage"] = json!([{
            "path":"sandboxV3RandItemHit",
            "payload":{"topicId":ctx.topic,"itemId":source_item,"gainItem":{"id":item,"count":total}},
        }]);
    }
    Ok(response)
}

fn buy_recruit(ctx: &mut Context<'_>) -> Result<Value> {
    rest(ctx)?;
    let constants = &ctx.data["gameConst"];
    let current = &mut ctx.save["current"];
    ensure!(
        on(&current["shop"]["recruit"]["show"]),
        "售货部当前没有招募位"
    );
    let can = number(&current["troop"]["canRecruit"]);
    let used = rows(&current["troop"]["currentRecruit"]).count() as i64;
    let roster = rows(&current["troop"]["slots"]).count() as i64;
    let max = number(&current["troop"]["maxRecruit"]);
    ensure!(roster + can - used < max, "小队已达到招募上限");
    let coin = coin_id(ctx.data, &constants["recruitCoinType"])?;
    let price = number(&current["shop"]["recruit"]["price"]);
    let bought = number(&ctx.private["shopRecruitBought"]) + 1;
    let limit = number(&constants["recruitBuyTime"]);
    ensure!(
        limit <= 0 || bought <= limit,
        "已达到本次休整期招募位购买上限"
    );
    change(&mut current["bag"]["coin"], coin, -price)?;
    current["troop"]["canRecruit"] = json!(can + 1);
    current["shop"]["recruit"]["price"] =
        json!(multiply(price, price_multiplier(&constants["recruitPriceMultiply"])?)?);
    current["shop"]["recruit"]["show"] =
        json!((limit <= 0 || bought < limit) && roster + can + 1 - used < max);
    ctx.private["shopRecruitBought"] = json!(bought);
    Ok(json!({}))
}

fn eat_food(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    rest(ctx)?;
    let id = request["charInstId"]
        .as_i64()
        .context("缺少干员编号")?
        .to_string();
    let recipe = name(request, "cookbook")?;
    let data = ctx.data["cookbookData"]
        .get(recipe)
        .context("未知的料理食谱")?;
    ensure!(
        rows(&ctx.save["inventory"]["cookbook"]).any(|value| value == recipe),
        "料理食谱尚未解锁"
    );
    let current = &mut ctx.save["current"];
    ensure!(
        current["troop"]["chars"][&id].is_object(),
        "干员不在当前小队"
    );
    let mut costs = BTreeMap::<&str, i64>::new();
    let water = name(&ctx.data["gameConst"], "essentialFoodMatItemId")?;
    costs.insert(water, 1);
    for ingredient in rows(&data["mainMatList"]).filter_map(Value::as_str) {
        *costs.entry(ingredient).or_default() += 1;
    }
    let spices = &request["sub"];
    ensure!(spices.is_array() || spices.is_null(), "调味料列表无效");
    ensure!(rows(spices).count() <= 2, "调味料过多");
    let mut attributes = BTreeSet::new();
    for spice in rows(spices) {
        let spice = spice.as_str().context("调味料无效")?;
        let config = ctx.data["cookSpiceData"]
            .get(spice)
            .context("未知的调味料")?;
        ensure!(
            attributes.insert(number(&config["attrType"])),
            "无法重复加入同类调味料"
        );
        *costs.entry(spice).or_default() += 1;
    }
    for (id, amount) in costs {
        change(&mut current["bag"]["material"], id, -amount)?;
    }
    current["troop"]["food"][id] = json!({"id":recipe,"sub":rows(spices).collect::<Vec<_>>()});
    Ok(json!({}))
}
