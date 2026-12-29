use super::production::current_stage_id;
use super::trade::item_type;
use super::*;

pub(in super::super) fn stage_shop<'a>(ctx: &Context<'a>, stage: &str, kind: &str) -> Option<&'a Value> {
    rows(&ctx.data["stageShopListData"][stage])
        .filter(|shop| {
            ctx.package
                .enum_text("enum__Torappu_SandboxV3ShopType", &shop["shopType"])
                == Some(kind)
        })
        .min_by_key(|shop| number(&shop["priority"]))
}

fn shop_rng(ctx: &Context<'_>, domain: &str, serial: i64) -> rand::rngs::StdRng {
    use rand::SeedableRng;

    let game = &ctx.save["current"]["game"];
    let seed = format!(
        "{}/{}/{serial}/{domain}",
        number(&game["openTs"]),
        number(&game["day"])
    );
    rand::rngs::StdRng::seed_from_u64(super::super::seed(ctx.uid, ctx.topic, number(&game["idx"]), &seed))
}

fn draw<'a>(
    rng: &mut impl rand::Rng,
    pool: &'a Value,
    candidates: &[&'a Value],
) -> Result<&'a Value> {
    use rand::distributions::{Distribution, WeightedIndex};

    if candidates.is_empty() {
        return list(&pool["guaranteeItemList"]).first().context("物品池无可选项或保底物品");
    }
    let weights = candidates.iter()
        .map(|row| Ok(row.config_count("weight")? as u64))
        .collect::<Result<Vec<_>>>()?;
    let distribution = WeightedIndex::new(weights).context("物品池权重无效")?;
    Ok(candidates[distribution.sample(rng)])
}

fn build_slots(ctx: &Context<'_>, shop: &Value, roll: i64) -> Result<Vec<Value>> {
    use rand::Rng;

    let id = name(shop, "shopId")?;
    let current = &ctx.save["current"];
    let effect = &current["effect"];
    let constants = &ctx.data["gameConst"];
    let displayed = (shop.config_count("displaySlot")? + number(&effect["shopSlotAdd"])).max(0) as usize;
    let discount_rate = (rate(constants, "shopDiscountRate")?
        + number(&effect["shopDiscountRate"]) as f64 / 100.0)
        .clamp(0.0, 1.0);
    let mut rng = shop_rng(ctx, id, roll);
    let mut slots = Vec::new();
    for option in rows(&ctx.data["shopDetailData"][id]["slotDataList"]).take(displayed) {
        let pool_id = name(option, "itemPoolId")?;
        let pool = &ctx.data["shopGoodPoolData"][pool_id];
        let goods = &ctx.data["shopGoodData"];
        let mut candidates = Vec::new();
        for row in pool["normalItemList"].as_array().context("缺少售货部商品池")? {
            let good_id = name(row, "goodId")?;
            let item = name(&goods[good_id], "itemId")?;
            let kind = item_type(ctx, item)?;
            if BagSlot::for_label(kind).is_some_and(|slot| {
                slot.is_collection()
                    && (rows(&current["bag"][slot.key()]).any(|value| value == item)
                        || slots.iter().any(|slot: &Value| slot["goodId"] == good_id))
            }) {
                continue;
            }
            candidates.push(row);
        }
        let good = draw(&mut rng, pool, &candidates).context("休整售货部商品池为空")?;
        let good_id = name(good, "goodId")?;
        let good = goods.get(good_id).context("休整售货部商品配置不存在")?;
        let value = good.config_count("value")?;
        let modifier = rate(option, "priceModifier")?;
        let original = (value as f64 * modifier).round() as i64;
        let price = if rng.gen_bool(discount_rate) {
            let min = rate(constants, "shopDiscountValueMin")?;
            let max = rate(constants, "shopDiscountValueMax")?;
            let discount = if min < max {
                rng.gen_range(min..=max)
            } else {
                min
            };
            (original as f64 * discount).round() as i64
        } else {
            original
        };
        let stock = good.config_i64("stock")?;
        slots.push(json!({
            "goodId":good_id, "sortId":option["sortId"],
            "stock":if stock < 0 { stock } else { stock + number(&effect["shopStockAdd"][good_id]) },
            "nowPrice":price, "oriPrice":original,
        }));
    }
    Ok(slots)
}

// 内容表以浮点数存储倍数；仅接受正整数倍率，避免将 2.0 误读为零。
pub(super) fn price_multiplier(value: &Value) -> Result<i64> {
    let factor = value.as_f64().context("缺少售货部价格倍率")?;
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
    let cap = constants.config_count("maxRefreshPrice")?;
    let mut price = multiply(constants.config_count("refreshPrice")?, rate)? / 100;
    let factor = price_multiplier(&constants["multiplyFactor"])?;
    for _ in free..roll {
        if price == 0 || price >= cap || factor == 1 {
            break;
        }
        price = price.saturating_mul(factor).min(cap);
    }
    Ok(price)
}

pub(in super::super) fn init_shop(ctx: &mut Context<'_>) -> Result<()> {
    let stage = current_stage_id(ctx)?;
    let show_battle = stage_shop(ctx, stage, "BATTLE").is_some();
    ctx.private["shopRefresh"] = json!(0);
    ctx.private["shopRecruitBought"] = json!(0);
    let mut state = json!({"shopId":"","slots":[],"recruit":{"show":false,"price":0},
        "refreshPrice":0,"sellPrice":{},"showBattleShop":show_battle});
    if let Some(shop) = stage_shop(ctx, stage, "REST") {
        let constants = &ctx.data["gameConst"];
        let effect = &ctx.save["current"]["effect"];
        let recruit = &ctx.save["current"]["troop"];

        state["shopId"] = shop["shopId"].clone();
        state["slots"] = Value::Array(build_slots(ctx, shop, 0)?);
        state["refreshPrice"] = json!(refresh_price(constants, effect, 0)?);
        let show = number(&ctx.save["current"]["game"]["day"]) > 1
            && rows(&recruit["slots"]).count() + (number(&recruit["canRecruit"]).max(0) as usize)
                < number(&recruit["maxRecruit"]).max(0) as usize;
        state["recruit"] = json!({"show":show,"price":constants.config_count("recruitStartPrice")?});
        let sells = entries(&ctx.data["shopSellData"])
            .map(|(id, row)| {
                let price = row.config_count("sellVal")? + number(&effect["sellPrice"][id]);
                Ok((id, price))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        state["sellPrice"] = json!(sells);
    }
    ctx.save["current"]["shop"] = state;
    Ok(())
}

pub(in super::super) fn shop_refresh(ctx: &mut Context<'_>) -> Result<Value> {
    rest(ctx)?;
    let shop = stage_shop(ctx, current_stage_id(ctx)?, "REST")
        .context("当前关卡没有休整售货部")?;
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
    ctx.save["current"]["shop"]["slots"] = Value::Array(slots);
    ctx.save["current"]["shop"]["refreshPrice"] = json!(next_price);
    Ok(json!({}))
}

pub(in super::super) fn shop_buy(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    rest(ctx)?;
    let index = request["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .context("无效的商品位置")?;
    let count = count(request)?;
    let slot = ctx.save["current"]["shop"]["slots"]
        .get(index)
        .context("售货部没有该商品")?;
    let good = &ctx.data["shopGoodData"][name(slot, "goodId")?];
    let stock = slot.config_i64("stock")?;
    ensure!(stock < 0 || stock >= count, "售货部库存不足");
    let price = multiply(slot.config_count("nowPrice")?, count)?;
    let total = multiply(good.config_count("count")?, count)?;
    ensure!(total > 0, "售货部商品配置无效");
    let source_item = name(good, "itemId")?;
    let kind = item_type(ctx, source_item)?;
    let random_item = matches!(kind, "RANDRELIC" | "RANDRECIPE");
    let (item, kind) = if random_item {
        ensure!(total == 1, "随机物资每次只能购买一份");
        let pool = name(&ctx.data["randomItemData"][source_item], "poolId")?;
        let pool = &ctx.data["itemRandomPoolData"][pool];
        let slot = if kind == "RANDRELIC" {
            BagSlot::Relic
        } else {
            BagSlot::Recipe
        };
        let owned = &ctx.save["current"]["bag"][slot.key()];
        let candidates: Vec<_> = pool["normalItemList"].as_array().context("缺少随机物资池")?.iter()
            .filter(|row| !rows(owned).any(|id| id == &row["itemId"]))
            .collect();
        let serial = number(&ctx.private["shopPurchase"]);
        let mut rng = shop_rng(ctx, "random-item", serial);
        let row = draw(&mut rng, pool, &candidates).context("随机物资池为空")?;
        let item = name(row, "itemId")?;
        let item_kind = item_type(ctx, item)?;
        ctx.private["shopPurchase"] =
            json!(serial.checked_add(1).context("售货部购买次数超出范围")?);
        (item, item_kind)
    } else {
        (source_item, kind)
    };
    let coin = coin_id(ctx.data, &good["coinType"])?;
    let slot = BagSlot::for_label(kind).context("未知的售货部物品类型")?;
    let bucket = slot.key();
    let bag = &mut ctx.save["current"]["bag"];
    if slot.is_collection() {
        let collection = bag[bucket].as_array_mut().context("背包收藏列表损坏")?;
        ensure!(
            total == 1 && !collection.iter().any(|value| value == item),
            "该物品已获得或购买数量无效"
        );
        collection.push(json!(item));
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
