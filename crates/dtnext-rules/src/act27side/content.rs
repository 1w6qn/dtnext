use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;

use crate::grant::RewardBundle;
use crate::item::ITEM_TYPE_ENUM;
use crate::RuleError;

use super::market::{Good, Offer};
use super::{ORIGINAL, RERUN, TYPE};

const TABLE: &str = "activity_table";

pub(super) struct Window {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub(super) fn window(package: &Package, id: &str) -> Option<Window> {
    let row = package.record(TABLE, "BasicInfo", id)?;
    if package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?)? != TYPE {
        return None;
    }
    Some(Window {
        start: row.i64("StartTime")?,
        end: row.i64("EndTime")?,
        reward_end: row.i64("RewardEndTime")?,
    })
}

pub(super) fn edition(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        window(package, id)
            .is_some_and(|w| (w.start..=if rewards { w.reward_end } else { w.end }).contains(&now))
    })
}

pub(super) struct MarketData<'a> {
    pub entry_stage: &'a str,
    pub launches: Vec<Launch<'a>>,
    goods: BTreeMap<&'a str, Good>,
    player_shop: &'a str,
    inquiries: Vec<(i64, i64)>,
}

pub(super) struct Launch<'a> {
    pub id: &'a str,
    pub start: i64,
    pub stage: Option<&'a str>,
    goods: [&'a str; 3],
}

pub(super) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

impl<'a> MarketData<'a> {
    pub fn load(package: &'a Package, id: &str) -> Result<Self, RuleError> {
        detail(package, id)
            .and_then(Self::read)
            .ok_or_else(|| RuleError::internal(format!("火山旅梦营业配置无效：{id}")))
    }

    fn read(row: Record<'a>) -> Option<Self> {
        let constants = row.table("ConstData")?;
        let player_shop = constants.str("PlayerShopId")?;
        let goods = tables(row.list("GoodDataMap")?)
            .map(|entry| {
                let entry = entry?;
                let id = entry.str("Key")?;
                let value = entry.table("Value")?;
                let purchase: [i64; 3] = prices(value.list("PurchasePrice")?)?.try_into().ok()?;
                let sell = prices(value.list("SellingPriceList")?)?;
                let shops = value.list("SellShopList")?;
                let shops = (0..shops.len())
                    .map(|idx| shops.str(idx).map(str::to_owned))
                    .collect::<Option<Vec<_>>>()?;
                if !(1..=11).contains(&sell.len())
                    || !(2..=3).contains(&shops.len())
                    || shops.iter().collect::<BTreeSet<_>>().len() != shops.len()
                    || !shops.iter().any(|shop| shop == player_shop)
                {
                    return None;
                }
                Some((
                    id,
                    Good {
                        id: id.to_owned(),
                        purchase_prices: purchase,
                        sell_prices: sell,
                        shops,
                        permanent: value.bool("IsPermanent").unwrap_or(false),
                    },
                ))
            })
            .collect::<Option<BTreeMap<_, _>>>()?;
        let mut launches = tables(row.list("GoodLaunchDataList")?)
            .map(|value| {
                let value = value?;
                let launch = Launch {
                    id: value.str("GroupId")?,
                    start: value.i64("StartTime")?,
                    stage: value.str("StageId").filter(|id| !id.is_empty()),
                    goods: [
                        value.str("DrinkId")?,
                        value.str("FoodId")?,
                        value.str("SouvenirId")?,
                    ],
                };
                launch
                    .goods
                    .iter()
                    .all(|id| goods.contains_key(id))
                    .then_some(launch)
            })
            .collect::<Option<Vec<_>>>()?;
        launches.sort_by_key(|launch| launch.start);
        let inquiries = tables(row.list("InquireDataList")?)
            .map(|value| {
                let value = value?;
                Some((value.i64("MileStonePt")?, value.i64("InquireCount")?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            entry_stage: constants.str("StageId")?,
            launches,
            goods,
            player_shop,
            inquiries,
        })
    }

    pub fn offer(&self, group: &str) -> Result<Offer<'_>, RuleError> {
        let launch = self
            .launches
            .iter()
            .find(|launch| launch.id == group)
            .ok_or_else(|| RuleError::internal("找不到本轮营业的商品组"))?;
        Ok(Offer {
            group_id: launch.id,
            goods: launch.goods.map(|id| &self.goods[id]),
            player_shop: self.player_shop,
        })
    }

    pub fn inquiries(&self, day: i64, points: i64) -> i64 {
        let limits = self.inquiries.iter().map(|(_, count)| *count);
        if day == 1 {
            limits.max().unwrap_or_default()
        } else {
            self.inquiries
                .iter()
                .filter(|(minimum, _)| *minimum <= points)
                .map(|(_, count)| *count)
                .max()
                .or_else(|| limits.min())
                .unwrap_or_default()
        }
    }
}

impl Launch<'_> {
    pub fn available(&self, state: &mut PlayerState, now: i64) -> bool {
        self.start <= now && self.stage.is_none_or(|id| super::passed(state, id))
    }
}

pub(super) fn milestones(package: &Package, id: &str) -> Result<Vec<Milestone>, RuleError> {
    detail(package, id)
        .and_then(|row| {
            tables(row.list("MileStoneList")?)
                .map(|entry| {
                    let entry = entry?;
                    Some(Milestone {
                        id: entry.str("MileStoneId")?.to_owned(),
                        points: entry.i64("NeedPointCnt")?,
                        reward: reward(package, entry.table("RewardItem")?)?,
                    })
                })
                .collect()
        })
        .ok_or_else(|| RuleError::internal(format!("火山旅梦营业奖励配置无效：{id}")))
}

pub(super) fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let list = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")?
        .table("Activity")?
        .list("TypeAct27SideData")?;
    tables(list).flatten().find_map(|entry| {
        (entry.str("Key")? == id)
            .then(|| entry.table("Value"))
            .flatten()
    })
}

fn reward(package: &Package, row: Record<'_>) -> Option<RewardBundle> {
    let ty = package.enum_name(ITEM_TYPE_ENUM, row.i64("Type")?)?;
    let count = row.i64("Count")?;
    (count > 0).then_some(RewardBundle::new(row.str("Id")?, count, ty))
}

fn prices(list: List<'_>) -> Option<Vec<i64>> {
    (0..list.len())
        .map(|idx| list.i64(idx).filter(|price| *price > 0))
        .collect()
}

fn tables(list: List<'_>) -> impl Iterator<Item = Option<Record<'_>>> {
    (0..list.len()).map(move |idx| list.table(idx))
}
