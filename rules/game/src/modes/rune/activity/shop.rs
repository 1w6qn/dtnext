use std::collections::BTreeSet;
use anyhow::{Context, ensure};
use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use super::{balance, check_entry, set_balance, ACTIVITY_PATH};
use super::native::{number, text};
use crate::grant::grant_reward;
use crate::rune::Tables;

const MAX_COUNT: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::modes::rune) struct Good {
    id: String,
    name: String,
    item_id: String,
    item_type: String,
    item_count: i64,
    stock: Option<i64>,
    price: i64,
    #[serde(skip)]
    tiers: Option<(String, Vec<Tier>)>,
}

#[derive(Debug, Clone)]
struct Tier {
    order: i64,
    price: i64,
    item: RewardBundle,
}

impl Good {
    fn item(&self) -> Value {
        json!({ "id": self.item_id, "type": self.item_type, "count": self.item_count })
    }

    fn detail(&self, slot: usize) -> Value {
        json!({
            "goodId": self.id,
            "slotId": slot,
            "price": self.price,
            "availCount": self.stock.unwrap_or(-1),
            "item": self.item(),
            "progressGoodId": "",
            "goodType": "NORMAL",
            "rarity": "",
        })
    }

    fn list_entry(&self, slot: usize) -> Value {
        let mut entry = self.detail(slot);
        entry["displayName"] = json!(self.name);
        entry["number"] = json!(self.item_count);
        entry
    }
}

fn native_item(package: &Package, row: &mut Value) -> anyhow::Result<RewardBundle> {
    let item = &mut row["item"];
    let ty = package.enum_name(dtnext_data::enums::ITEM_TYPE, number(item, "type")?)
        .context("初代合约商品物品类型无效")?;
    item["type"] = json!(ty);
    let id = text(item, "id")?;
    let count = number(item, "count")?;
    ensure!((1..=MAX_COUNT).contains(&count) && matches!(ty, "CHAR_SKIN" | "GOLD" | "CARD_EXP" | "MATERIAL")
        && (ty != "CHAR_SKIN" || count == 1), "初代合约商品数量或类型无效 {id}");
    Ok(RewardBundle::new(id, count, ty))
}

fn display_name(package: &Package, reward: &RewardBundle) -> anyhow::Result<String> {
    let name = if reward.item_type == "CHAR_SKIN" {
        package.skin(&reward.id).and_then(|skin| skin.table("DisplaySkin"))
            .and_then(|display| display.str("SkinName"))
    } else {
        package.item(&reward.id).and_then(|item| item.str("Name"))
    };
    Ok(name.with_context(|| format!("初代合约商品 {} 缺少物品名称", reward.id))?.to_owned())
}

pub(super) fn native(package: &Package, data: &mut Value) -> anyhow::Result<Vec<Good>> {
    let mut progress = std::collections::BTreeMap::new();
    if let Some(groups) = data["shopData"]["progressGoods"].as_object_mut() {
        for (id, list) in groups {
            let rows = list.as_array_mut().context("初代合约阶梯商品列表不合法")?;
            rows.sort_by_key(|row| row.field_i64("order"));
            let mut offers = Vec::new();
            for row in rows {
                let order = number(row, "order")?;
                let price = number(row, "price")?;
                ensure!((1..=MAX_COUNT).contains(&price) && !offers.last().is_some_and(|t: &Tier| t.order == order),
                    "初代合约阶梯商品价格无效或档位重复 {id}");
                let item = native_item(package, row)?;
                offers.push(Tier { order, price, item });
            }
            ensure!(!offers.is_empty(), "初代合约阶梯商品没有档位 {id}");
            progress.insert(id.clone(), offers);
        }
    }
    let source = data["shopData"]["shopGoods"].as_object_mut().context("初代合约缺少原生商品表")?;
    let mut goods = Vec::new();
    for (id, entry) in source {
        ensure!(entry["goodId"] == *id, "初代合约商品与目录键不一致 {id}");
        let kind = package.enum_name("enum__Torappu_Act5D1Data_GoodType", number(entry, "goodType")?)
            .with_context(|| format!("初代合约商品类型无效 {id}"))?;
        entry["goodType"] = json!(kind);
        let (item, price, stock, tiers) = match kind {
            "NORMAL" => {
                let stock = number(entry, "availCount")?;
                (native_item(package, entry)?, number(entry, "price")?, (stock != -1).then_some(stock), None)
            }
            "PROGRESS" => {
                if entry["item"].is_object() && entry["item"].field_str("id").is_some_and(|id| !id.is_empty()) {
                    native_item(package, entry)?;
                }
                let key = text(entry, "progressGoodId")?;
                let offers = progress.get(key).with_context(|| format!("初代合约缺少阶梯商品 {key}"))?;
                (offers[0].item.clone(), offers[0].price, Some(1), Some((key.to_owned(), offers.clone())))
            }
            _ => anyhow::bail!("初代合约未知商品类型 {kind}"),
        };
        number(entry, "slotId")?;
        let name = display_name(package, &item)?;
        goods.push(Good {
            id: id.to_owned(), name, item_id: item.id, item_type: item.item_type,
            item_count: item.count, stock, price, tiers,
        });
    }
    ensure!(!goods.is_empty(), "初代合约原生商店为空");
    validate(&goods)?;
    goods.sort_by_key(|entry| data["shopData"]["shopGoods"][&entry.id]["slotId"].as_i64());
    Ok(goods)
}

pub(super) fn validate(goods: &[Good]) -> anyhow::Result<()> {
    let mut ids = BTreeSet::new();
    for good in goods {
        ensure!(
            !good.id.is_empty()
                && ids.insert(good.id.as_str())
                && !good.name.is_empty()
                && !good.item_id.is_empty()
                && matches!(
                    good.item_type.as_str(),
                    "CHAR_SKIN" | "GOLD" | "CARD_EXP" | "MATERIAL"
                )
                && (1..=MAX_COUNT).contains(&good.item_count)
                && (1..=MAX_COUNT).contains(&good.price)
                && good
                    .stock
                    .is_none_or(|stock| (1..=MAX_COUNT).contains(&stock))
                && (good.item_type != "CHAR_SKIN"
                    || (good.item_count == 1 && good.stock == Some(1))),
            "初代危机合约商品配置非法：{}",
            good.id,
        );
    }
    Ok(())
}

pub(super) fn detail_goods(tables: &Tables) -> Map<String, Value> {
    tables
        .economy
        .goods
        .iter()
        .enumerate()
        .map(|(slot, good)| (good.id.clone(), good.detail(slot)))
        .collect()
}

pub fn goods_list(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    activity_id: &str,
) -> RuleResult<(Vec<Value>, Value)> {
    tables.enabled_day(now)?;
    check_entry(state, activity_id)?;
    let goods = tables
        .economy
        .goods
        .iter()
        .enumerate()
        .map(|(slot, good)| match &tables.native {
            Some(data) => {
                let mut entry = data["shopData"]["shopGoods"][&good.id].clone();
                entry["displayName"] = json!(good.name);
                entry["number"] = json!(good.item_count);
                entry
            }
            None => good.list_entry(slot),
        })
        .collect();
    let progress = tables.native.as_ref().and_then(|data| data["shopData"].get("progressGoods"))
        .cloned().unwrap_or_else(|| json!({}));
    Ok((goods, progress))
}

pub fn buy_goods(
    state: &mut PlayerState,
    tables: &Tables,
    package: Option<&Package>,
    now: i64,
    activity_id: &str,
    good_id: &str,
    count: i64,
) -> RuleResult<Value> {
    tables.enabled_day(now)?;
    check_entry(state, activity_id)?;
    RuleError::reject_if(!(1..=MAX_COUNT).contains(&count), "机密圣所购买数量非法")?;
    let good = tables
        .economy
        .goods
        .iter().find(|good| good.id == good_id).or_bad_request("机密圣所商品不存在")?;
    let [activity, kind, id] = ACTIVITY_PATH;
    let (path, progress, reward, price) = if let Some((key, tiers)) = &good.tiers {
        RuleError::reject_if(count != 1, "阶梯商品一次只能兑换一档")?;
        let path = [activity, kind, id, "shop", "progressInfo", key.as_str()];
        let index = match state.get(&path) {
            Some(entry) => {
                RuleError::reject_if(entry.field_i64("count") != Some(0), "阶梯商品已兑完")?;
                tiers.iter().position(|tier| Some(tier.order) == entry.field_i64("order"))
                    .or_internal("机密圣所阶梯进度无对应档位")?
            }
            None => 0,
        };
        let tier = &tiers[index];
        let next = crate::shop::history::Progress::after_purchase(
            tier.order, tiers.get(index + 1).map(|next| next.order),
        );
        (path, next.value(), tier.item.clone(), tier.price)
    } else {
        let path = [activity, kind, id, "shop", "info", good_id];
        let bought = state.get_i64_or_zero(&path);
        let total = bought.checked_add(count)
            .filter(|total| bought >= 0 && *total <= MAX_COUNT).or_bad_request("机密圣所购买数量超出上限")?;
        RuleError::reject_if(good.stock.is_some_and(|stock| total > stock), "机密圣所商品库存不足")?;
        let price = good.price.checked_mul(count).or_bad_request("机密圣所兑换价格超出上限")?;
        let amount = good.item_count.checked_mul(count)
            .filter(|amount| *amount <= MAX_COUNT).or_bad_request("机密圣所兑换数量超出上限")?;
        (path, json!(total), RewardBundle::new(&good.item_id, amount, &good.item_type), price)
    };
    let remaining = balance(state, "coin")
        .checked_sub(price).filter(|coin| *coin >= 0).or_bad_request("合约赏金不足")?;
    match reward.item_type.as_str() {
        "CHAR_SKIN" => RuleError::reject_if(state.owns_skin(&reward.id), "已拥有该时装")?,
        "GOLD" => RuleError::reject_if(
            state.get_i64_or_zero(&["status", "gold"]).checked_add(reward.count).is_none(),
            "龙门币数量超出上限",
        )?,
        "MATERIAL" | "CARD_EXP" => RuleError::reject_if(
            state.inventory_count(&reward.id).checked_add(reward.count).is_none_or(|total| total > MAX_COUNT),
            "物品数量超出上限",
        )?,
        _ => {}
    }
    RuleError::internal_if(!grant_reward(state, package, now, &reward)?, "机密圣所商品发放失败")?;
    set_balance(state, "coin", remaining)?;
    state.set_value(&path, progress)?;
    Ok(crate::grant::reward_item_without_char(&reward))
}
