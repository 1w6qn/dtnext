use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;
use crate::RuleError;

use super::{ORIGINAL, RERUN, TYPE};

const TABLE: &str = "activity_table";

pub(super) struct Schedule {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub(super) fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    if ![ORIGINAL, RERUN].contains(&id) {
        return None;
    }
    let basic = package.record(TABLE, "BasicInfo", id)?;
    let activity_type = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    (basic.str("Id") == Some(id)
        && activity_type == TYPE
        && 0 < start
        && start <= end
        && end <= reward_end)
        .then_some(Schedule {
            start,
            end,
            reward_end,
        })
}

pub(super) fn records(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |index| list.table(index))
}

pub(super) fn dict<'a>(
    row: Record<'a>,
    field: &str,
) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    row.list(field)
        .into_iter()
        .flat_map(records)
        .filter_map(|entry| Some((entry.str("Key")?, entry.table("Value")?)))
}

pub(super) fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let activity = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")?
        .table("Activity")?;
    dict(activity, "TypeAct3d0Data").find_map(|(key, value)| (key == id).then_some(value))
}

pub(super) fn milestones(row: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    row.list("MileStoneInfo").into_iter().flat_map(records)
}

pub(super) fn milestone_item<'a>(row: Record<'a>, faction: &str) -> Option<Record<'a>> {
    match row.i64("MileStoneType").unwrap_or(0) {
        0 => row.table("NormalItem"),
        1 => dict(row, "SpecialItemDict").find_map(|(key, item)| (key == faction).then_some(item)),
        _ => None,
    }
}

pub(super) fn boxes(row: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    row.list("GachaBoxInfo").into_iter().flat_map(records)
}

pub(super) struct BoxConfig<'a> {
    pub price: i64,
    pub key: Option<&'a str>,
    pub next: Option<&'a str>,
    pub infinite: bool,
    pub goods: Vec<Good<'a>>,
}

pub(super) struct Good<'a> {
    pub id: &'a str,
    pub category: &'a str,
    pub count: i64,
    pub weight: i64,
    pub reward: GoodReward,
}

pub(super) enum GoodReward {
    Item(RewardBundle),
    Clue(String),
}

pub(super) fn box_config<'a>(
    package: &'a Package,
    detail: Record<'a>,
    row: Record<'a>,
    faction: &str,
) -> Result<BoxConfig<'a>, RuleError> {
    let invalid = || RuleError::internal("火蓝之心扭蛋池内容不完整");
    let pool_id = row.str("GachaBoxId").ok_or_else(invalid)?;
    let price = row
        .i64("TokenNumOnce")
        .filter(|&count| count > 0)
        .ok_or_else(invalid)?;
    let infinite = match row.i64("BoxType").unwrap_or(0) {
        0 => false,
        1 => true,
        _ => return Err(invalid()),
    };
    let list = if infinite {
        "InfinitePoolList"
    } else {
        "LimitedPoolList"
    };
    let pool = dict(detail, list)
        .find_map(|(key, value)| (key == pool_id).then_some(value))
        .and_then(|pool| pool.list("PoolItemInfo"))
        .ok_or_else(invalid)?;
    let goods = records(pool)
        .map(|good| {
            let id = good.str("GoodId").ok_or_else(invalid)?;
            let reward = match good.i64("GoodType").unwrap_or(0) {
                0 => GoodReward::Item(
                    good.table("ItemInfo")
                        .and_then(|item| reward(package, item))
                        .ok_or_else(invalid)?,
                ),
                1 => {
                    let clue = dict(detail, "CampItemMapInfo")
                        .find_map(|(key, value)| (key == id).then_some(value))
                        .and_then(|row| {
                            dict(row, "ItemDict")
                                .find_map(|(key, value)| (key == faction).then_some(value))
                        })
                        .and_then(|item| item.str("Id"))
                        .ok_or_else(invalid)?;
                    GoodReward::Clue(clue.to_owned())
                }
                _ => return Err(invalid()),
            };
            let count = if infinite {
                1
            } else {
                // 客户端目录保留零库存奖品，FBO 省略为零的标量。
                good.i64("TotalCount").unwrap_or(0)
            };
            if count < 0 {
                return Err(invalid());
            }
            Ok(Good {
                id,
                category: good.str("Type").unwrap_or_default(),
                count,
                weight: good.i64("Weight").filter(|&weight| weight > 0).unwrap_or(1),
                reward,
            })
        })
        .collect::<Result<_, RuleError>>()?;
    Ok(BoxConfig {
        price,
        key: row.str("KeyGoodId").filter(|key| !key.is_empty()),
        next: row.str("NextGachaBoxInfoId").filter(|id| !id.is_empty()),
        infinite,
        goods,
    })
}

pub(super) fn percentages(row: Record<'_>, pool: &str) -> BTreeMap<String, u64> {
    let configured = dict(row, "InfinitePercent")
        .find_map(|(key, entry)| (key == pool).then_some(entry))
        .and_then(|entry| entry.list("PercentDict"));
    if let Some(entries) = configured {
        return records(entries)
            .filter_map(|entry| {
                Some((
                    entry.str("Key")?.to_owned(),
                    u64::try_from(entry.i64("Value")?).ok()?,
                ))
            })
            .collect();
    }
    // 2019 年第六池的分类比例由当期 PRTS 记录保留，现代内容包的 InfinitePercent 为空。
    if pool == "gachabox6" {
        return [
            ("典藏".to_owned(), 55),
            ("珍稀".to_owned(), 15),
            ("流通".to_owned(), 30),
        ]
        .into();
    }
    BTreeMap::new()
}

pub(super) fn reward(package: &Package, row: Record<'_>) -> Option<RewardBundle> {
    let id = row.str("Id").filter(|id| !id.is_empty())?;
    let count = row.i64("Count").filter(|&count| count > 0)?;
    let kind = package.enum_name(crate::item::ITEM_TYPE_ENUM, row.i64("Type")?)?;
    Some(RewardBundle::new(id, count, kind))
}

pub(super) fn replication(package: &Package, item_id: &str) -> Option<(i64, RewardBundle)> {
    let rows = package
        .record("replicate_table", "Replications", RERUN)?
        .list("ReplicateList")?;
    records(rows).find_map(|entry| {
        let item = entry.table("Item")?;
        if item.str("Id") != Some(item_id) {
            return None;
        }
        let cap = item.i64("Count").filter(|&value| value > 0)?;
        let token = reward(package, entry.table("ReplicateTokenItem")?)?;
        (token.item_type == "REP_COIN").then_some((cap, token))
    })
}
