use std::collections::BTreeSet;

use anyhow::ensure;
use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{balance, check_entry, set_balance, ACTIVITY_PATH};
use crate::grant::grant_reward;
use crate::rune::Tables;
use crate::RuleError;

const MAX_COUNT: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::game_modes::rune) struct Good {
    id: String,
    name: String,
    item_id: String,
    item_type: String,
    item_count: i64,
    stock: Option<i64>,
    price: i64,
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
    activity_id: &str,
) -> Result<Vec<Value>, RuleError> {
    tables.enabled_day()?;
    check_entry(state, activity_id)?;
    Ok(tables
        .economy
        .goods
        .iter()
        .enumerate()
        .map(|(slot, good)| good.list_entry(slot))
        .collect())
}

pub fn buy_goods(
    state: &mut PlayerState,
    tables: &Tables,
    package: Option<&Package>,
    now: i64,
    activity_id: &str,
    good_id: &str,
    count: i64,
) -> Result<Value, RuleError> {
    tables.enabled_day()?;
    check_entry(state, activity_id)?;
    if !(1..=MAX_COUNT).contains(&count) {
        return Err(RuleError::bad_request("机密圣所购买数量非法"));
    }
    let good = tables
        .economy
        .goods
        .iter()
        .find(|good| good.id == good_id)
        .ok_or_else(|| RuleError::bad_request("机密圣所商品不存在"))?;
    let [activity, kind, id] = ACTIVITY_PATH;
    let path = [activity, kind, id, "shop", "info", good_id];
    let bought = state.get_i64(&path).unwrap_or_default();
    let total = bought
        .checked_add(count)
        .filter(|total| bought >= 0 && *total <= MAX_COUNT)
        .ok_or_else(|| RuleError::bad_request("机密圣所购买数量超出上限"))?;
    if good.stock.is_some_and(|stock| total > stock) {
        return Err(RuleError::bad_request("机密圣所商品库存不足"));
    }
    let price = good
        .price
        .checked_mul(count)
        .ok_or_else(|| RuleError::bad_request("机密圣所兑换价格超出上限"))?;
    let remaining = balance(state, "coin")
        .checked_sub(price)
        .filter(|coin| *coin >= 0)
        .ok_or_else(|| RuleError::bad_request("合约赏金不足"))?;
    let amount = good
        .item_count
        .checked_mul(count)
        .filter(|amount| *amount <= MAX_COUNT)
        .ok_or_else(|| RuleError::bad_request("机密圣所兑换数量超出上限"))?;
    match good.item_type.as_str() {
        "CHAR_SKIN"
            if state
                .get_i64(&["skin", "characterSkins", &good.item_id])
                .is_some_and(|owned| owned > 0) =>
        {
            return Err(RuleError::bad_request("已拥有该时装"));
        }
        "GOLD"
            if state
                .get_i64(&["status", "gold"])
                .unwrap_or_default()
                .checked_add(amount)
                .is_none() =>
        {
            return Err(RuleError::bad_request("龙门币数量超出上限"));
        }
        "MATERIAL" | "CARD_EXP"
            if state
                .inventory_count(&good.item_id)
                .checked_add(amount)
                .is_none_or(|total| total > MAX_COUNT) =>
        {
            return Err(RuleError::bad_request("物品数量超出上限"));
        }
        _ => {}
    }
    let reward = RewardBundle::new(&good.item_id, amount, &good.item_type);
    if !grant_reward(state, package, now, &reward)? {
        return Err(RuleError::internal("机密圣所商品发放失败"));
    }
    set_balance(state, "coin", remaining)?;
    state.set_i64(&path, total)?;
    Ok(json!({ "id": good.item_id, "type": good.item_type, "count": amount, "charGet": null }))
}
