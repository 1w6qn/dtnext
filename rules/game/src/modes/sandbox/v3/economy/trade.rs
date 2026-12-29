use super::production::cap_base_coin;
use super::*;

pub(super) fn coin_id<'a>(data: &'a Value, coin_type: &Value) -> Result<&'a str> {
    entries(&data["shopCoinTypeData"])
        .find(|(key, value)| {
            *key == coin_type.str_or_empty()
                || value["coinTye"].as_i64() == coin_type.as_i64() && coin_type.is_number()
        })
        .and_then(|(_, value)| value["itemId"].as_str())
        .context("未知的重启锚点商店币种")
}

pub(super) fn item_type<'a>(ctx: &Context<'a>, id: &str) -> Result<&'a str> {
    ctx.items[id]["itemType"].as_str().with_context(|| format!("未知的生息演算物品 {id}"))
}

pub(super) fn passed(save: &Value, node: &str) -> bool {
    number(&save["map"]["node"][node]["state"]) == 2
}

pub(super) fn good_available(ctx: &Context<'_>, id: &str) -> bool {
    let description = ctx.data["baseShopGoodExtraData"][id]["unlockDesc"].str_or_empty();
    if let Some(code) = description.strip_prefix("通关") {
        return entries(&ctx.data["mainMapData"]["nodes"]).any(|(id, node)| {
            ctx.data["stageData"][node["stageId"].str_or_empty()]["code"].as_str()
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

pub(in super::super) fn home_buy(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    let id = name(request, "goodId")?;
    let count = count(request)?;
    let good = ctx.data["baseShopGoodData"]
        .get(id)
        .context("未知的基地商品")?;
    ensure!(good_available(ctx, id), "基地商品尚未解锁");
    let item = name(good, "itemId")?;
    let ty = item_type(ctx, item)?;
    let purchased = number(&ctx.save["base"]["shop"]["good"][id]["count"]);
    let next_count = purchased.checked_add(count).context("购买数量超出范围")?;
    ensure!(next_count <= i32::MAX as i64, "购买数量超出范围");
    let stock = good.config_i64("stock")?;
    ensure!(stock < 0 || next_count <= stock, "基地商品库存不足");
    let cost = multiply(good.config_count("value")?, count)?;
    let gain = multiply(good.config_count("count")?, count)?;
    ensure!(gain > 0, "基地商品数量配置无效");
    let coin = coin_id(ctx.data, &good["coinType"])?;
    let inventory = &mut ctx.save["inventory"];
    if ty == "COOKBOOK" {
        ensure!(count == 1, "食谱只能购买一份");
        let recipes = inventory["cookbook"]
            .as_array_mut()
            .context("食谱列表损坏")?;
        ensure!(!recipes.iter().any(|value| value == item), "食谱已解锁");
        recipes.push(json!(item));
    } else {
        change(&mut inventory["trap"], item, gain)?;
    }
    change(&mut inventory["coin"], coin, -cost)?;
    ctx.save["base"]["shop"]["good"][id]["count"] = json!(next_count);
    Ok(json!({"items":[{"id":item,"count":gain}]}))
}

pub(super) fn rest(ctx: &Context<'_>) -> Result<()> {
    ensure!(
        matches!(
            ctx.save["current"]["state"].as_i64(),
            Some(INIT_GAP | NORM_GAP)
        ),
        "当前不在建设休整期"
    );
    Ok(())
}

pub(in super::super) fn sell(ctx: &mut Context<'_>, request: &Value, home: bool) -> Result<Value> {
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
    let unit = row.config_positive("countInUnit")?;
    ensure!(count % unit == 0, "物品数量不符合出售单位");
    let coin = coin_id(ctx.data, &row["sellCoinType"])?;
    let price = if home {
        row.config_count("sellVal")?
    } else {
        match ctx.save["current"]["shop"]["sellPrice"].get(item) {
            Some(value) => value.as_i64().context("售货部回收单价无效")?,
            None => row.config_count("sellVal")?,
        }
    };
    let gain = multiply(price, count / unit)?;
    let slot = if home {
        BagSlot::Trap
    } else {
        BagSlot::for_label(item_type(ctx, item)?).context("未知的外勤物品类型")?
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
        cap_base_coin(ctx, coin)?;
        number(&ctx.save["inventory"]["coin"][coin])
            .saturating_sub(before)
            .max(0)
    } else {
        gain
    };
    Ok(json!({"items":[{"id":coin,"count":credited}]}))
}
