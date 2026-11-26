use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{random, RuleError};

pub(super) struct Good {
    pub id: String,
    pub purchase_prices: [i64; 3],
    pub sell_prices: Vec<i64>,
    pub shops: Vec<String>,
    pub permanent: bool,
}

pub(super) struct Offer<'a> {
    pub group_id: &'a str,
    pub goods: [&'a Good; 3],
    pub player_shop: &'a str,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(try_from = "i64", into = "i64")]
pub(super) enum Phase {
    #[default]
    BeforeSale = 0,
    Purchase = 1,
    Sell = 2,
    BeforeSettle = 3,
    AfterSettle = 4,
}

impl From<Phase> for i64 {
    fn from(phase: Phase) -> Self {
        phase as Self
    }
}

impl TryFrom<i64> for Phase {
    type Error = &'static str;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::BeforeSale),
            1 => Ok(Self::Purchase),
            2 => Ok(Self::Sell),
            3 => Ok(Self::BeforeSettle),
            4 => Ok(Self::AfterSettle),
            _ => Err("风情街营业阶段无效"),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Market {
    pub state: Phase,
    stock: BTreeMap<String, i64>,
    sale: Option<Sale>,
    #[serde(skip)]
    pub hidden: HiddenMarket,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct HiddenMarket {
    quotes: BTreeMap<String, Quotes>,
    rival_stock: BTreeMap<String, BTreeMap<String, i64>>,
}

#[derive(Deserialize, Serialize)]
struct Quotes {
    prices: BTreeMap<String, i64>,
    known: BTreeSet<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Sale {
    state_sell: usize,
    inquire: Inquiries,
    group_id: String,
    buyers: BTreeMap<String, i64>,
    purchases_tmp: BTreeMap<String, Vec<PurchaseForecast>>,
    purchases: BTreeMap<String, BTreeMap<String, Purchase>>,
    sells_tmp: BTreeMap<String, Vec<SellForecast>>,
    sells: BTreeMap<String, BTreeMap<String, Sell>>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Inquiries {
    cur: i64,
    max: i64,
}

type Estimates = BTreeMap<String, Vec<i64>>;

#[derive(Deserialize, Serialize)]
struct PurchaseForecast {
    strategy: i64,
    shops: Estimates,
}

#[derive(Deserialize, Serialize)]
struct SellForecast {
    price: i64,
    shops: Estimates,
}

#[derive(Deserialize, Serialize)]
struct Purchase {
    strategy: i64,
    count: i64,
}

#[derive(Deserialize, Serialize)]
struct Sell {
    price: i64,
    count: i64,
    bonus: i64,
}

impl Market {
    pub fn group_id(&self) -> Option<&str> {
        self.sale
            .as_ref()
            .map(|sale| sale.group_id.as_str())
            .filter(|id| !id.is_empty())
    }

    pub fn check_next_day(&self) -> Result<(), RuleError> {
        if matches!(self.state, Phase::BeforeSale | Phase::AfterSettle) {
            return Ok(());
        }
        Err(RuleError::bad_request("请先结算当前营业日"))
    }

    pub fn refresh_inquiries(&mut self, max: i64) {
        if matches!(self.state, Phase::Purchase | Phase::Sell) {
            if let Some(sale) = &mut self.sale {
                sale.inquire = Inquiries { cur: max, max };
            }
        }
    }

    pub fn start(
        &mut self,
        offer: &Offer<'_>,
        business_day: i64,
        inquiries: i64,
        seed: u64,
    ) -> Result<(), RuleError> {
        if self.state == Phase::Purchase {
            return Ok(());
        }
        self.check_next_day()?;
        for good in offer.goods {
            if !(2..=3).contains(&good.shops.len())
                || !good.shops.iter().any(|shop| shop == offer.player_shop)
                || good.shops.iter().collect::<BTreeSet<_>>().len() != good.shops.len()
                || good.sell_prices.is_empty()
                || good.sell_prices.iter().any(|price| *price <= 0)
                || good.purchase_prices.iter().any(|price| *price <= 0)
            {
                return Err(RuleError::internal("风情街商品配置无效"));
            }
        }

        // 国服首日样本为 630 位餐饮顾客及 30 位纪念品顾客，
        // 次日为 810 和 50。后续增长与上限由服务端拟合。
        let growth = business_day.saturating_sub(1).clamp(0, 5);
        let food_and_drink = 7 + growth * 2;
        let drink = 1 + (random::splitmix64(seed) % (food_and_drink as u64 - 1)) as i64;
        let traffic = [drink * 90, (food_and_drink - drink) * 90, 30 + growth * 20];
        self.sale = Some(Sale {
            inquire: Inquiries {
                cur: inquiries,
                max: inquiries,
            },
            group_id: offer.group_id.to_owned(),
            buyers: offer
                .goods
                .iter()
                .zip(traffic)
                .map(|(good, count)| (good.id.clone(), count))
                .collect(),
            ..Sale::default()
        });
        self.hidden.quotes.clear();
        self.state = Phase::Purchase;
        Ok(())
    }

    pub fn inquire_purchase(
        &mut self,
        offer: &Offer<'_>,
        good_id: &str,
        shop_id: &str,
        seed: u64,
    ) -> Result<(), RuleError> {
        if self.state != Phase::Purchase {
            return Err(RuleError::bad_request("当前无法打探进货策略"));
        }
        let good = offer
            .goods
            .into_iter()
            .find(|good| good.id == good_id)
            .ok_or_else(|| RuleError::bad_request("当前商品未上市"))?;
        if shop_id == offer.player_shop || !good.shops.iter().any(|shop| shop == shop_id) {
            return Err(RuleError::bad_request("此店未参与该商品的进货"));
        }

        let sale = self.sale_mut(offer)?;
        let buyers = sale.buyers(good)?;
        let buyers_by_shop = sale.purchases.entry(good.id.clone()).or_default();
        if buyers_by_shop.contains_key(shop_id) {
            return Ok(());
        }
        sale.inquire.spend()?;
        buyers_by_shop.insert(
            shop_id.to_owned(),
            Purchase {
                strategy: rival_strategy(seed, good, shop_id),
                count: 0,
            },
        );
        let predictions = (0..3)
            .map(|strategy| {
                let shops = forecasts(good, buyers, |shop| {
                    if shop == offer.player_shop {
                        vec![strategy]
                    } else if let Some(known) = buyers_by_shop.get(shop) {
                        vec![known.strategy]
                    } else {
                        vec![0, 1, 2]
                    }
                });
                PurchaseForecast { strategy, shops }
            })
            .collect();
        sale.purchases_tmp.insert(good.id.clone(), predictions);
        Ok(())
    }

    pub fn purchase(
        &mut self,
        offer: &Offer<'_>,
        strategy_ids: &[i64],
        seed: u64,
    ) -> Result<(), RuleError> {
        let [drink, food, souvenir] = strategy_ids else {
            return Err(RuleError::bad_request("请选择三种商品的进货策略"));
        };
        let strategies = [*drink, *food, *souvenir];
        if strategies.iter().any(|strategy| !(0..3).contains(strategy)) {
            return Err(RuleError::bad_request("未知的进货策略"));
        }
        let phase = self.state;
        let sale = self.sale_mut(offer)?;
        if matches!(
            phase,
            Phase::Sell | Phase::BeforeSettle | Phase::AfterSettle
        ) && offer.goods.iter().zip(strategies).all(|(good, strategy)| {
            sale.purchases
                .get(&good.id)
                .and_then(|shops| shops.get(offer.player_shop))
                .is_some_and(|purchase| purchase.strategy == strategy)
        }) {
            return Ok(());
        }
        if phase != Phase::Purchase {
            return Err(RuleError::bad_request("当前不是进货阶段"));
        }

        let mut purchases = BTreeMap::new();
        for (good, strategy) in offer.goods.into_iter().zip(strategies) {
            let buyers = sale.buyers(good)?;
            let known = sale.purchases.get(&good.id);
            let bids: Vec<_> = good
                .shops
                .iter()
                .map(|shop| {
                    if shop == offer.player_shop {
                        strategy
                    } else {
                        known
                            .and_then(|shops| shops.get(shop))
                            .map_or_else(|| rival_strategy(seed, good, shop), |row| row.strategy)
                    }
                })
                .collect();
            let shops = good
                .shops
                .iter()
                .zip(&bids)
                .zip(distribute(buyers, &bids))
                .map(|((shop, &strategy), count)| (shop.clone(), Purchase { strategy, count }))
                .collect();
            purchases.insert(good.id.clone(), shops);
        }
        sale.purchases = purchases;
        sale.state_sell = 1;
        self.state = Phase::Sell;
        Ok(())
    }

    pub fn inquire_sell(&mut self, offer: &Offer<'_>, seed: u64) -> Result<(), RuleError> {
        if self.state != Phase::Sell {
            return Err(RuleError::bad_request("当前无法打探售价"));
        }
        let sale = matching_sale(self.sale.as_mut(), offer)?;
        let good = sale.current_good(offer)?;
        let buyers = sale.buyers(good)?;
        let quotes = self
            .hidden
            .quotes
            .entry(good.id.clone())
            .or_insert_with(|| Quotes::load(good, offer.player_shop, sale, buyers, seed));
        let Some((shop, _)) = quotes
            .prices
            .iter()
            .filter(|(shop, _)| !quotes.known.contains(*shop))
            .max_by_key(|(_, price)| *price)
        else {
            return Ok(());
        };
        sale.inquire.spend()?;
        quotes.known.insert(shop.clone());
        let known_top = quotes.known.iter().map(|shop| quotes.prices[shop]).min();
        let predictions = good
            .sell_prices
            .iter()
            .map(|&price| {
                let shops = forecasts(good, buyers, |shop| {
                    if shop == offer.player_shop {
                        vec![-price]
                    } else if quotes.known.contains(shop) {
                        vec![-quotes.prices[shop]]
                    } else {
                        good.sell_prices
                            .iter()
                            .filter(|&&price| known_top.is_none_or(|top| price <= top))
                            .map(|&price| -price)
                            .collect()
                    }
                });
                SellForecast { price, shops }
            })
            .collect();
        sale.sells_tmp.insert(good.id.clone(), predictions);
        Ok(())
    }

    pub fn sell(&mut self, offer: &Offer<'_>, price: i64, seed: u64) -> Result<(), RuleError> {
        let sale = matching_sale(self.sale.as_mut(), offer)?;
        if matches!(self.state, Phase::BeforeSettle | Phase::AfterSettle)
            && sale
                .sells
                .get(&offer.goods[2].id)
                .and_then(|shops| shops.get(offer.player_shop))
                .is_some_and(|row| row.price == price)
        {
            return Ok(());
        }
        if self.state != Phase::Sell {
            return Err(RuleError::bad_request("当前不是售卖阶段"));
        }
        let good = sale.current_good(offer)?;
        if !good.sell_prices.contains(&price) {
            let previous = sale
                .state_sell
                .checked_sub(2)
                .and_then(|index| offer.goods.get(index));
            if previous
                .and_then(|good| sale.sells.get(&good.id))
                .and_then(|shops| shops.get(offer.player_shop))
                .is_some_and(|row| row.price == price)
            {
                return Ok(());
            }
            return Err(RuleError::bad_request("定价超出该商品的可选范围"));
        }
        let purchases = sale.purchases.get(&good.id).ok_or_else(invalid_sale)?;
        let buyers = sale.buyers(good)?;
        let quotes = self
            .hidden
            .quotes
            .entry(good.id.clone())
            .or_insert_with(|| Quotes::load(good, offer.player_shop, sale, buyers, seed));
        let prices: Vec<_> = good
            .shops
            .iter()
            .map(|shop| {
                if shop == offer.player_shop {
                    price
                } else {
                    quotes.prices[shop]
                }
            })
            .collect();
        let bids: Vec<_> = prices.iter().map(|&price| -price).collect();
        let counts = good
            .shops
            .iter()
            .zip(distribute(buyers, &bids))
            .map(|(shop, buyers)| {
                let purchased = purchases.get(shop).ok_or_else(invalid_sale)?.count;
                let retained = if !good.permanent {
                    None
                } else if shop == offer.player_shop {
                    self.stock.get(&good.id).copied()
                } else {
                    self.hidden
                        .rival_stock
                        .get(&good.id)
                        .and_then(|shops| shops.get(shop))
                        .copied()
                };
                Ok(buyers.min(
                    purchased
                        .saturating_add(retained.unwrap_or_default())
                        .max(0),
                ))
            })
            .collect::<Result<Vec<_>, RuleError>>()?;
        let turnovers: Vec<_> = prices
            .iter()
            .zip(&counts)
            .map(|(&price, &count)| price.saturating_mul(count))
            .collect();
        let bonuses = [5000, 2000, 1000];
        let shops = good
            .shops
            .iter()
            .zip(prices.into_iter().zip(counts).zip(&turnovers))
            .map(|(shop, ((price, count), turnover))| {
                let rank = turnovers.iter().filter(|other| *other > turnover).count();
                let bonus = bonuses[rank];
                (
                    shop.clone(),
                    Sell {
                        price,
                        count,
                        bonus,
                    },
                )
            })
            .collect();
        sale.sells.insert(good.id.clone(), shops);
        if sale.state_sell == offer.goods.len() {
            self.state = Phase::BeforeSettle;
        } else {
            sale.state_sell += 1;
        }
        Ok(())
    }

    pub fn settle(&mut self, offer: &Offer<'_>) -> Result<Option<i64>, RuleError> {
        if self.state == Phase::AfterSettle {
            return Ok(None);
        }
        if self.state != Phase::BeforeSettle {
            return Err(RuleError::bad_request("请先售卖三种商品"));
        }
        let sale = self
            .sale
            .as_ref()
            .filter(|sale| sale.group_id == offer.group_id)
            .ok_or_else(invalid_sale)?;
        let mut profit = 0i64;
        let mut stock = BTreeMap::new();
        let mut rival_stock = BTreeMap::new();
        for good in offer.goods {
            let purchases = sale.purchases.get(&good.id).ok_or_else(invalid_sale)?;
            let sells = sale.sells.get(&good.id).ok_or_else(invalid_sale)?;
            let purchased = purchases.get(offer.player_shop).ok_or_else(invalid_sale)?;
            let sold = sells.get(offer.player_shop).ok_or_else(invalid_sale)?;
            let price = usize::try_from(purchased.strategy)
                .ok()
                .and_then(|strategy| good.purchase_prices.get(strategy))
                .ok_or_else(invalid_sale)?;
            profit = profit
                .saturating_sub(price.saturating_mul(purchased.count))
                .saturating_add(sold.price.saturating_mul(sold.count))
                .saturating_add(sold.bonus);
            if good.permanent {
                let previous = self.stock.get(&good.id).copied().unwrap_or_default();
                stock.insert(
                    good.id.clone(),
                    remaining(previous, purchased.count, sold.count),
                );
                let previous_rivals = self.hidden.rival_stock.get(&good.id);
                let mut rivals = BTreeMap::new();
                for shop in good
                    .shops
                    .iter()
                    .filter(|shop| shop.as_str() != offer.player_shop)
                {
                    let bought = purchases.get(shop).ok_or_else(invalid_sale)?.count;
                    let sold = sells.get(shop).ok_or_else(invalid_sale)?.count;
                    let previous = previous_rivals
                        .and_then(|shops| shops.get(shop))
                        .copied()
                        .unwrap_or_default();
                    rivals.insert(shop.clone(), remaining(previous, bought, sold));
                }
                rival_stock.insert(good.id.clone(), rivals);
            }
        }
        self.stock = stock;
        self.hidden.rival_stock = rival_stock;
        self.state = Phase::AfterSettle;
        Ok(Some(profit))
    }

    fn sale_mut(&mut self, offer: &Offer<'_>) -> Result<&mut Sale, RuleError> {
        matching_sale(self.sale.as_mut(), offer)
    }
}

impl Quotes {
    fn load(good: &Good, player_shop: &str, sale: &Sale, buyers: i64, seed: u64) -> Self {
        let rivals: Vec<_> = good
            .shops
            .iter()
            .filter(|shop| shop.as_str() != player_shop)
            .collect();
        let mut quotes = Self {
            prices: rivals
                .iter()
                .map(|&shop| (shop.clone(), rival_price(seed, good, shop)))
                .collect(),
            known: BTreeSet::new(),
        };
        let Some(forecasts) = sale.sells_tmp.get(&good.id).filter(|rows| !rows.is_empty()) else {
            return quotes;
        };

        // 导入的官服存档没有服务器随机种子。已展示的报价范围仍能约束对手实际定价。
        let first = rivals[0];
        let second = rivals.get(1).copied();
        let second_prices = second.map_or(&[0][..], |_| good.sell_prices.as_slice());
        let guesses = (
            quotes.prices[first],
            second.map_or(0, |shop| quotes.prices[shop]),
        );
        let candidates = std::iter::once(guesses).chain(
            good.sell_prices
                .iter()
                .flat_map(|&first| second_prices.iter().map(move |&second| (first, second))),
        );
        let Some((first_price, second_price)) =
            candidates.into_iter().find(|&(first_price, second_price)| {
                forecasts.iter().all(|row| {
                    let bids: Vec<_> = good
                        .shops
                        .iter()
                        .map(|shop| {
                            if shop == first {
                                -first_price
                            } else if Some(shop) == second {
                                -second_price
                            } else {
                                -row.price
                            }
                        })
                        .collect();
                    good.shops
                        .iter()
                        .zip(distribute(buyers, &bids))
                        .all(|(shop, demand)| {
                            row.shops
                                .get(shop)
                                .is_none_or(|range| match range.as_slice() {
                                    [exact] => demand == *exact,
                                    [low, high] => (*low..=*high).contains(&demand),
                                    _ => true,
                                })
                        })
                })
            })
        else {
            return quotes;
        };
        quotes.prices.insert(first.clone(), first_price);
        if let Some(shop) = second {
            quotes.prices.insert(shop.clone(), second_price);
        }
        if forecasts.iter().all(|row| {
            good.shops
                .iter()
                .all(|shop| row.shops.get(shop).is_some_and(|range| range.len() == 1))
        }) {
            quotes.known.extend(quotes.prices.keys().cloned());
        } else if let Some((shop, _)) = quotes.prices.iter().max_by_key(|(_, price)| *price) {
            quotes.known.insert(shop.clone());
        }
        quotes
    }
}

impl Inquiries {
    fn spend(&mut self) -> Result<(), RuleError> {
        if self.cur <= 0 {
            return Err(RuleError::bad_request("今日打探次数已用尽"));
        }
        self.cur -= 1;
        Ok(())
    }
}

impl Sale {
    fn buyers(&self, good: &Good) -> Result<i64, RuleError> {
        self.buyers
            .get(&good.id)
            .copied()
            .filter(|count| *count >= 0)
            .ok_or_else(invalid_sale)
    }

    fn current_good<'a>(&self, offer: &Offer<'a>) -> Result<&'a Good, RuleError> {
        self.state_sell
            .checked_sub(1)
            .and_then(|index| offer.goods.get(index).copied())
            .ok_or_else(invalid_sale)
    }
}

fn matching_sale<'a>(
    sale: Option<&'a mut Sale>,
    offer: &Offer<'_>,
) -> Result<&'a mut Sale, RuleError> {
    sale.filter(|sale| sale.group_id == offer.group_id)
        .ok_or_else(invalid_sale)
}

fn invalid_sale() -> RuleError {
    RuleError::bad_request("风情街尚未开始营业或记录无效")
}

fn remaining(previous: i64, bought: i64, sold: i64) -> i64 {
    previous.saturating_add(bought).saturating_sub(sold).max(0)
}

fn rival_strategy(seed: u64, good: &Good, shop: &str) -> i64 {
    (rival_roll(seed, good, shop, 0) % 3) as i64
}

fn rival_price(seed: u64, good: &Good, shop: &str) -> i64 {
    let index = rival_roll(seed, good, shop, 1) % good.sell_prices.len() as u64;
    good.sell_prices[index as usize]
}

fn rival_roll(seed: u64, good: &Good, shop: &str, salt: u64) -> u64 {
    let hash = good
        .id
        .bytes()
        .chain([0])
        .chain(shop.bytes())
        .fold(seed ^ salt, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        });
    random::splitmix64(hash)
}

fn distribute(buyers: i64, bids: &[i64]) -> Vec<i64> {
    // 抓包中三店的名次权重为 4/3/2，两店为 3/2。并列共用其最高名次权重。
    let weights: Vec<i64> = bids
        .iter()
        .map(|bid| {
            let rank = bids.iter().filter(|other| *other > bid).count();
            (bids.len() + 1 - rank) as i64
        })
        .collect();
    let total: i64 = weights.iter().sum();
    weights
        .into_iter()
        .map(|weight| buyers.saturating_mul(weight) / total)
        .collect()
}

fn forecasts(
    good: &Good,
    buyers: i64,
    mut options_for_shop: impl FnMut(&str) -> Vec<i64>,
) -> Estimates {
    // 一种商品最多三家店，穷举未打探店的出价即可得到精确的上下界。
    let options: Vec<_> = good
        .shops
        .iter()
        .map(|shop| options_for_shop(shop))
        .collect();
    let third = options.get(2).map_or(&[0][..], Vec::as_slice);
    let mut ranges = [(i64::MAX, i64::MIN); 3];
    for &first in &options[0] {
        for &second in &options[1] {
            for &third in third {
                let bids = [first, second, third];
                for ((min, max), count) in ranges
                    .iter_mut()
                    .zip(distribute(buyers, &bids[..options.len()]))
                {
                    *min = (*min).min(count);
                    *max = (*max).max(count);
                }
            }
        }
    }
    good.shops
        .iter()
        .zip(ranges)
        .map(|(shop, (min, max))| {
            let span = if min == max {
                vec![min]
            } else {
                vec![min, max]
            };
            (shop.clone(), span)
        })
        .collect()
}
