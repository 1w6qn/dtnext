use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::content::Activity;
use crate::{random::next_u64, RuleError};

const FIXED_REFRESH_PRICE: i64 = 99;
const SLOT_PRICES: [i64; 4] = [8, 18, 28, 40];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Shop {
    pub coin: i64,
    pub good: Vec<Option<Good>>,
    pub free_card_cnt: i64,
    pub refresh_price: i64,
    pub slot_price: i64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Good {
    pub id: String,
    pub price: i64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ShopCounters {
    paid_count: i64,
    refresh_count: i64,
}

impl ShopCounters {
    pub(super) fn resume(shop: &Shop, challenge: &str, round: i64) -> Self {
        let base = card_price(challenge, round, 0, 0);
        let step = card_price(challenge, round, 0, 1) - base;
        let paid_count = shop
            .good
            .iter()
            .flatten()
            .next()
            .map_or(0, |offer| offer.price.saturating_sub(base).max(0) / step);
        // 导入档只保留当前价格。按达到该报价的最少刷新次数恢复。
        let refresh_count = if (1..FIXED_REFRESH_PRICE).contains(&shop.refresh_price) {
            shop.refresh_price * 2 - 1
        } else {
            0
        };
        Self {
            paid_count,
            refresh_count,
        }
    }
}

impl Shop {
    pub(super) fn new(
        activity: &Activity,
        challenge_id: &str,
        round: i64,
        coin: i64,
        slots: i64,
        owned: &BTreeMap<String, i64>,
        rng: &mut u64,
    ) -> Self {
        let fixed = fixed_goods(challenge_id, round);
        let stock = match fixed {
            Some((stock, _)) => fixed_stock(activity, stock, owned),
            None => draw_stock(activity, challenge_id, round, slots, owned, rng),
        };
        let free_card_cnt = fixed
            .map_or_else(
                || starting_free_purchases(challenge_id, round),
                |(_, free)| free,
            )
            .min(stock.len() as i64);
        let price = card_price(challenge_id, round, free_card_cnt, 0);
        Self {
            coin,
            good: make_goods(stock, activity.offers, price),
            free_card_cnt,
            refresh_price: if fixed.is_some() {
                FIXED_REFRESH_PRICE
            } else {
                0
            },
            slot_price: slot_price(activity, slots),
        }
    }

    pub(super) fn buy_card(
        &mut self,
        activity: &Activity,
        challenge_id: &str,
        round: i64,
        owned: &mut BTreeMap<String, i64>,
        slot: i64,
        counters: &mut ShopCounters,
    ) -> Result<(), RuleError> {
        let slot = usize::try_from(slot).map_err(|_| RuleError::bad_request("无效的工艺货位"))?;
        let offer = self
            .good
            .get_mut(slot)
            .and_then(Option::as_mut)
            .ok_or_else(|| RuleError::bad_request("该货位没有可购买的工艺"))?;
        let level = owned.get(&offer.id).copied().unwrap_or_default();
        if !activity.cards.contains_key(&offer.id) || level >= activity.card_max_level {
            return Err(RuleError::bad_request("该工艺无法继续升级"));
        }
        let price = offer.price;
        if price < 0 {
            return Err(RuleError::internal("工艺价格无效"));
        }
        if self.coin < price {
            return Err(RuleError::bad_request("周边兑换券不足"));
        }

        let id = offer.id.clone();
        let new_level = level + 1;
        owned.insert(id.clone(), new_level);
        self.good[slot] = None;
        self.coin -= price;
        if self.free_card_cnt > 0 {
            self.free_card_cnt -= 1;
        } else {
            counters.paid_count = counters.paid_count.saturating_add(1);
        }
        if new_level == activity.card_max_level {
            for item in &mut self.good {
                if item.as_ref().is_some_and(|good| good.id == id) {
                    *item = None;
                }
            }
        }
        let next_price = card_price(challenge_id, round, self.free_card_cnt, counters.paid_count);
        for item in self.good.iter_mut().flatten() {
            item.price = next_price;
        }
        Ok(())
    }

    pub(super) fn buy_slot(&mut self, slots: &mut i64) -> Result<(), RuleError> {
        if self.slot_price <= 0 {
            return Err(RuleError::bad_request("本轮没有可购买的操作台"));
        }
        if self.coin < self.slot_price {
            return Err(RuleError::bad_request("周边兑换券不足"));
        }
        self.coin -= self.slot_price;
        self.slot_price = -1;
        *slots += 1;
        Ok(())
    }

    pub(super) fn refresh(
        &mut self,
        activity: &Activity,
        challenge_id: &str,
        round: i64,
        slots: i64,
        owned: &BTreeMap<String, i64>,
        rng: &mut u64,
        counters: &mut ShopCounters,
    ) -> Result<(), RuleError> {
        if fixed_goods(challenge_id, round).is_some() {
            return Err(RuleError::bad_request("本轮工艺陈列固定"));
        }
        if self.coin < self.refresh_price {
            return Err(RuleError::bad_request("周边兑换券不足"));
        }
        let mut next_rng = *rng;
        let stock = draw_stock(activity, challenge_id, round, slots, owned, &mut next_rng);
        if stock.is_empty() {
            return Err(RuleError::bad_request("暂无可刷新的工艺"));
        }

        self.coin -= self.refresh_price;
        counters.refresh_count += 1;
        self.refresh_price = (counters.refresh_count + 1) / 2;
        let price = card_price(challenge_id, round, self.free_card_cnt, counters.paid_count);
        self.good = make_goods(stock, activity.offers, price);
        *rng = next_rng;
        Ok(())
    }
}

// 固定货架和免费次数来自 BWIKI 的课程速查表，活动包只提供工艺与轮次配置。
fn fixed_goods(challenge: &str, round: i64) -> Option<(&'static [&'static str], i64)> {
    match (challenge, round) {
        ("challenge_1", 1) => Some((&["card_fire_2"], 1)),
        ("challenge_1", 2) | ("challenge_3", 2) => Some((&["card_fire_3"], 1)),
        ("challenge_3", 1) => Some((&["card_fire_1", "card_fire_2"], 2)),
        ("challenge_3", 3) => Some((&["card_fire_1", "card_fire_4"], 2)),
        ("challenge_3", 4) => Some((&["card_fire_2", "card_fire_2"], 2)),
        ("challenge_3", 5) => Some((&["card_fire_4", "card_fire_4"], 2)),
        ("challenge_4", 1) => Some((&["card_leaf_1", "card_leaf_2"], 2)),
        ("challenge_4", 2) => Some((&["card_leaf_1", "card_leaf_2", "card_leaf_3"], 1)),
        ("challenge_5", 1) => Some((&["card_sand_1", "card_sand_2"], 2)),
        ("challenge_5", 2) => Some((&["card_leaf_1", "card_sand_1", "card_sand_2"], 1)),
        ("challenge_5", 5) => Some((&["card_sand_3", "card_sand_3", "card_sand_3"], 0)),
        ("challenge_6", 1) => Some((&["card_clst_1", "card_clst_2"], 2)),
        ("challenge_6", 2) => Some((&["card_leaf_1", "card_clst_1", "card_clst_2"], 1)),
        ("challenge_9", 1) => Some((&["card_fire_1", "card_fire_1", "card_fire_2"], 3)),
        ("challenge_9", 2) => Some((&["card_fire_2", "card_fire_2", "card_fire_2"], 3)),
        ("challenge_8", _) => Some((&[], 0)),
        _ => None,
    }
}

fn starting_free_purchases(challenge: &str, round: i64) -> i64 {
    match (challenge, round) {
        ("challenge_7", 1) => 2,
        ("challenge_10", 1) => 3,
        _ => 0,
    }
}

fn card_price(challenge: &str, round: i64, free: i64, paid: i64) -> i64 {
    if free > 0 {
        return 0;
    }
    // 公开攻略记录了严格评价课程的价格例外，其余课程按每次付费上涨一券。
    match (challenge, round) {
        ("challenge_10", 13..) => 2_i64.saturating_add(paid.saturating_mul(5)),
        ("challenge_9" | "challenge_10", _) => 2 + paid.min(3),
        _ => 3_i64.saturating_add(paid),
    }
}

fn slot_price(activity: &Activity, slots: i64) -> i64 {
    if slots >= activity.max_slots {
        return -1;
    }
    usize::try_from(slots - activity.initial_slots)
        .ok()
        .and_then(|index| SLOT_PRICES.get(index).copied())
        .unwrap_or(-1)
}

fn fixed_stock<'a>(
    activity: &Activity,
    ids: &[&'a str],
    owned: &BTreeMap<String, i64>,
) -> Vec<&'a str> {
    let mut stock = Vec::new();
    for &id in ids.iter().take(activity.offers) {
        let available = activity.card_max_level - owned.get(id).copied().unwrap_or_default();
        let offered = stock.iter().filter(|&&existing| existing == id).count() as i64;
        if available > offered && activity.cards.contains_key(id) {
            stock.push(id);
        }
    }
    stock
}

fn draw_stock<'a>(
    activity: &'a Activity,
    challenge: &str,
    round: i64,
    slots: i64,
    owned: &BTreeMap<String, i64>,
    rng: &mut u64,
) -> Vec<&'a str> {
    let starter = matches!((challenge, round), ("challenge_7" | "challenge_10", 1));
    let mut candidates: Vec<_> = activity
        .cards
        .iter()
        .filter(|(id, card)| {
            owned.get(id.as_str()).copied().unwrap_or_default() < activity.card_max_level
                && (!starter || card.rank == 1)
                && (challenge != "challenge_7" || id.as_str() != "card_sand_3" || slots >= 5)
        })
        .map(|(id, _)| id.as_str())
        .collect();
    // 专修课始终留出对应工艺，避免抽牌让该轮失去达标所需的组合。
    let preferred: &[&str] = match challenge {
        "challenge_4" => &["card_leaf_2", "card_leaf_3"],
        "challenge_5" => &["card_sand_1", "card_sand_2", "card_sand_3"],
        "challenge_6" => &["card_leaf_1", "card_clst_1", "card_clst_2"],
        "challenge_9" => &["card_fire_3", "card_fire_4"],
        _ if starter => &["card_leaf_1", "card_sand_1"],
        _ => &[],
    };
    let mut stock = Vec::new();
    for id in preferred.iter().take(activity.offers) {
        if let Some(index) = candidates.iter().position(|candidate| candidate == id) {
            stock.push(candidates.swap_remove(index));
        }
    }
    while stock.len() < activity.offers && !candidates.is_empty() {
        let index = (next_u64(rng) % candidates.len() as u64) as usize;
        stock.push(candidates.swap_remove(index));
    }
    for index in (1..stock.len()).rev() {
        let other = (next_u64(rng) % (index + 1) as u64) as usize;
        stock.swap(index, other);
    }
    stock
}

fn make_goods(stock: Vec<&str>, offers: usize, price: i64) -> Vec<Option<Good>> {
    let mut goods: Vec<_> = stock
        .into_iter()
        .map(|id| {
            Some(Good {
                id: id.to_owned(),
                price,
            })
        })
        .collect();
    goods.resize_with(offers, || None);
    goods
}
