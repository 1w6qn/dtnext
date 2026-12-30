use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde_json::{json, Value};

use super::{entries, has_code, item_name, list, number, strings, table, text, Context};

struct Purchase {
    id: String,
    name: String,
    count: i64,
    cost: i64,
}

#[derive(Default)]
struct Total {
    bought: i64,
    spent: i64,
    limited: i64,
}

impl Total {
    fn buy(&mut self, ctx: &mut Context, shop: Option<&Value>, purchase: Purchase) -> Result<()> {
        let Purchase {
            id,
            name,
            count,
            cost,
        } = purchase;
        let (path, body) = match shop {
            Some(shop) => (
                "/templateShop/buyGood",
                json!({"shopId": shop["shopId"], "goodId": id, "count": count}),
            ),
            None => ("/shop/buySocialGood", json!({"goodId": id, "count": count})),
        };
        if !ctx.dry {
            if let Err(error) = ctx.post(path, body) {
                let message = format!("{error:#}").to_ascii_lowercase();
                if has_code(&message, "5680") || message.contains("buy count exceed max count") {
                    self.limited += count;
                    ctx.detail(format!("{name} 已达购买上限，跳过"));
                    return Ok(());
                }
                return Err(error);
            }
        }
        self.bought += count;
        self.spent += cost;
        let prefix = if ctx.dry { "[演练] " } else { "" };
        if let Some(shop) = shop {
            let currency = text(&shop["price"]["itemId"]);
            let unit = if currency.is_empty() {
                "活动代币"
            } else {
                item_name(table("item_table")?, currency)
            };
            ctx.detail(format!(
                "{prefix}{} {name} ×{count}（-{cost} {unit}）",
                text(&shop["name"])
            ));
        } else {
            ctx.detail(format!("{name} -{cost} 信用点"));
        }
        Ok(())
    }

    fn limit_note(&self) -> String {
        if self.limited == 0 {
            String::new()
        } else {
            format!("（{} 件已达上限）", self.limited)
        }
    }
}

fn keywords(value: &Value) -> impl Iterator<Item = &str> {
    strings(value).map(str::trim).filter(|s| !s.is_empty())
}

fn credit_plan(
    data: &Value,
    config: &Value,
    goods: &[Value],
    items: &Value,
) -> (Vec<Purchase>, usize) {
    let mut remaining = number(&data["status"]["socialPoint"]);
    let reserve = number(&config["reserve"]).max(0);
    let purchased: BTreeSet<_> = list(&data["shop"]["SOCIAL"]["info"])
        .iter()
        .map(|v| text(&v["id"]))
        .collect();
    let mut ordered = Vec::new();
    for good in goods {
        let id = text(&good["goodId"]);
        let item_id = text(&good["item"]["id"]);
        let name = item_name(items, item_id);
        let display = text(&good["displayName"]);
        let matches = |field: &str| {
            keywords(&config[field]).any(|key| {
                key == id || display.contains(key) || name.contains(key) || item_id.contains(key)
            })
        };
        let Some(price) = good["price"].as_i64().filter(|p| *p >= 0) else {
            continue;
        };
        ordered.push((
            !matches("priority"),
            price,
            id,
            good,
            matches("blacklist"),
            if name.is_empty() { display } else { name },
        ));
    }
    ordered.sort_by_key(|row| (row.0, row.1));
    let mut seen = BTreeSet::new();
    let mut plan = Vec::new();
    let mut skipped = 0;
    for (ordinary, price, id, good, blocked, name) in ordered {
        if id.is_empty() || !seen.insert(id) || number(&good["availCount"]) <= 0 {
            continue;
        }
        if purchased.contains(id) {
            skipped += 1;
            continue;
        }
        if blocked || price > remaining || (ordinary && remaining - price < reserve) {
            continue;
        }
        let units = number(&good["item"]["count"]);
        let label = if units > 1 {
            format!("{name}×{units}")
        } else {
            name.into()
        };
        remaining -= price;
        plan.push(Purchase {
            id: id.into(),
            name: label,
            count: 1,
            cost: price,
        });
    }
    (plan, skipped)
}

pub(crate) fn shop(ctx: &mut Context) -> Result<String> {
    if ctx.dry {
        for (field, label) in [("priority", "优先级"), ("blacklist", "黑名单")] {
            let names = keywords(&ctx.config["shop"][field])
                .collect::<Vec<_>>()
                .join("、");
            ctx.detail(format!(
                "{label} {}",
                if names.is_empty() { "无" } else { &names }
            ));
        }
        ctx.detail(format!("保留线 {}", number(&ctx.config["shop"]["reserve"])));
        return Ok("[演练] 未查询信用商店".into());
    }
    let response = ctx.post("/shop/getSocialGoodList", json!({}))?;
    let goods = list(&response["goodList"]);
    if goods.is_empty() {
        return Ok("信用商店没有商品".into());
    }
    let (plan, skipped) = credit_plan(&ctx.data, &ctx.config["shop"], goods, table("item_table")?);
    let mut total = Total::default();
    for purchase in plan {
        total.buy(ctx, None, purchase)?;
    }
    if skipped > 0 {
        ctx.detail(format!("今日已购买 {skipped} 件，跳过"));
    }
    let discounts = goods.iter().filter(|v| number(&v["discount"]) > 0).count();
    if discounts > 0 {
        ctx.detail(format!("今日有 {discounts} 件折扣商品"));
    }
    let note = total.limit_note();
    if total.bought == 0 {
        return Ok(format!(
            "没有购买（信用点 {}）{note}",
            number(&ctx.data["status"]["socialPoint"])
        ));
    }
    Ok(format!(
        "购买 {} 件，花费 {} 信用点{note}",
        total.bought, total.spent
    ))
}

fn activity_plan(
    shop: &Value,
    state: &Value,
    config: &Value,
    items: &Value,
    mut budget: i64,
) -> Vec<Purchase> {
    let mut coin = number(&state["coin"]);
    let reserve = number(&config["reserve"]).max(0);
    let purchased: BTreeMap<_, _> = list(&state["info"])
        .iter()
        .map(|v| (text(&v["id"]), number(&v["count"]).max(0)))
        .collect();
    let mut ordered = Vec::new();
    for good in list(&shop["goods"]) {
        let (Some(id), Some(item)) = (good["goodId"].as_str(), good["itemId"].as_str()) else {
            continue;
        };
        let name = item_name(items, item);
        let haystack = [id, item, name, text(&good["group"])]
            .join(" ")
            .to_lowercase();
        let matches = |field: &str| {
            keywords(&config[field]).any(|key| haystack.contains(&key.to_lowercase()))
        };
        let price = number(&good["price"]);
        let remaining = number(&good["limit"]).max(0) - purchased.get(id).copied().unwrap_or(0);
        if price > 0 && remaining > 0 && !matches("blacklist") {
            ordered.push((!matches("priority"), id, name, price, remaining));
        }
    }
    ordered.sort_by_key(|row| row.0);
    let mut plan = Vec::new();
    for (ordinary, id, name, price, remaining) in ordered {
        let spendable = if ordinary { coin - reserve } else { coin };
        let count = budget.min(remaining).min(spendable / price);
        if count <= 0 {
            continue;
        }
        let cost = price * count;
        coin -= cost;
        budget -= count;
        plan.push(Purchase {
            id: id.into(),
            name: name.into(),
            count,
            cost,
        });
        if budget == 0 {
            break;
        }
    }
    plan
}

pub(crate) fn activity_shop(ctx: &mut Context) -> Result<String> {
    let shops = &table("template-shops")?["shops"];
    if entries(shops).next().is_none() {
        return Ok("活动商店数据不可用，本次跳过".into());
    }
    let now = ctx.now();
    let mut open = Vec::new();
    for (_, shop) in entries(shops) {
        let Some(start) = shop["startTime"].as_i64() else {
            continue;
        };
        let end = shop["endTime"]
            .as_i64()
            .filter(|n| *n > 0)
            .unwrap_or(i64::MAX);
        if start <= now && now <= end && !list(&shop["goods"]).is_empty() {
            open.push((end, text(&shop["shopId"]), shop));
        }
    }
    if open.is_empty() {
        return Ok("当前没有开放中的活动商店".into());
    }
    open.sort_by_key(|&(end, id, _)| (end, id));
    let items = table("item_table")?;
    let max = ctx.config["activityShop"]["maxBuys"]
        .as_i64()
        .unwrap_or(20)
        .clamp(1, 200);
    let mut total = Total::default();
    let mut stores = 0;
    for (_, id, shop) in open {
        let state = &ctx.data["tshop"][id];
        let name = text(&shop["name"]);
        if !state.is_object() {
            ctx.detail(format!("{name} 尚未解锁"));
            continue;
        }
        if number(&state["coin"]) <= 0 {
            ctx.detail(format!("{name} 代币为 0"));
            continue;
        }
        let plan = activity_plan(
            shop,
            state,
            &ctx.config["activityShop"],
            items,
            max - total.bought,
        );
        if plan.is_empty() {
            ctx.detail(format!("{name} 没有符合条件的商品"));
            continue;
        }
        stores += 1;
        for purchase in plan {
            total.buy(ctx, Some(shop), purchase)?;
        }
        if total.bought >= max {
            break;
        }
    }
    let note = total.limit_note();
    if total.bought == 0 {
        return Ok(format!("没有可购买的活动商店商品{note}"));
    }
    let action = if ctx.dry {
        "[演练] 计划购买"
    } else {
        "购买"
    };
    Ok(format!(
        "{stores} 家活动商店{action} {} 件，花费 {}{note}",
        total.bought, total.spent
    ))
}
