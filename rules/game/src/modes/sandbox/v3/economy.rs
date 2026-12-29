mod building;
mod market;
mod production;
mod trade;

pub(super) use building::{home_save, home_upgrade};
use market::price_multiplier;
pub(super) use market::{init_shop, shop_buy, shop_refresh, stage_shop};
pub(super) use production::{harvest, refresh_shop_goods, sync_base};
use trade::{coin_id, rest};
pub(super) use trade::{home_buy, sell};

use crate::modes::sandbox::{flag as on, required_text as name, ConfigValue};
use std::collections::{BTreeMap, BTreeSet};
use anyhow::{bail, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use super::base_layout::{self, parse_cell, Board, Building};
use super::{add_unique, list, number, BagSlot, Context, INIT_GAP, NORM_GAP};

pub(super) fn refresh_production(ctx: &mut Context<'_>) -> Result<Value> {
    sync_base(ctx)?;
    ensure!(on(&ctx.save["base"]["production"]["unlock"]), "基地生产尚未解锁");
    ctx.save["base"]["production"]["refreshTs"] = json!(ctx.now);
    Ok(json!({}))
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.array_items()
}

fn entries(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value.object_entries()
        .map(|(key, value)| (key.as_str(), value))
}

fn condition_param(params: &Value) -> Result<i64> {
    params[0].as_str()
        .context("基地升级条件缺少字符串参数")?
        .parse().context("基地升级条件参数不是整数")
}

fn rate(row: &Value, key: &str) -> Result<f64> {
    row[key].as_f64()
        .filter(|value| *value >= 0.0)
        .with_context(|| format!("生息演算倍率 {key} 缺失或无效"))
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

pub(super) fn buy_recruit(ctx: &mut Context<'_>) -> Result<Value> {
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
    let price = current["shop"]["recruit"].config_count("price")?;
    let bought = number(&ctx.private["shopRecruitBought"]) + 1;
    let limit = constants.config_count("recruitBuyTime")?;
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

pub(super) fn eat_food(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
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
    let spices = list(&request["sub"]);
    ensure!(spices.len() <= 2, "调味料过多");
    let mut attributes = BTreeSet::new();
    for spice in spices {
        let spice = spice.as_str().context("调味料无效")?;
        let config = ctx.data["cookSpiceData"]
            .get(spice)
            .context("未知的调味料")?;
        ensure!(
            attributes.insert(config.config_i64("attrType")?),
            "无法重复加入同类调味料"
        );
        *costs.entry(spice).or_default() += 1;
    }
    for (id, amount) in costs {
        change(&mut current["bag"]["material"], id, -amount)?;
    }
    current["troop"]["food"][id] = json!({"id":recipe,"sub":spices});
    Ok(json!({}))
}
