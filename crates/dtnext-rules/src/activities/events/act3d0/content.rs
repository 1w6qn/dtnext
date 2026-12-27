use crate::activities::shared::content::Schedule;
use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_data::List;

pub(super) use crate::activities::shared::tables::dictionary as dict;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use super::{ORIGINAL, RERUN, TYPE};

pub(super) fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    if ![ORIGINAL, RERUN].contains(&id) {
        return None;
    }
    Schedule::verified(package, id, TYPE)
}

pub(super) fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activities::shared::tables::detail_entries(package, "TypeAct3d0Data")
        .find_map(|(key, row)| (key == id).then_some(row))
}

pub(super) fn milestones(row: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    row.list("MileStoneInfo").into_iter().flat_map(List::records)
}

pub(super) fn milestone_item<'a>(row: Record<'a>, faction: &str) -> Option<Record<'a>> {
    match row.enum_name("MileStoneType", "enum__Torappu_Act3D0Data_GoodType")? {
        "NORMAL" => row.table("NormalItem"),
        "SPECIAL" => row.dict_record("SpecialItemDict", faction),
        _ => None,
    }
}

pub(super) fn boxes(row: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    row.list("GachaBoxInfo").into_iter().flat_map(List::records)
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
    pub weight: u64,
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
) -> RuleResult<BoxConfig<'a>> {
    let invalid = || RuleError::internal("火蓝之心扭蛋池内容不完整");
    let pool_id = row.str("GachaBoxId").ok_or_else(invalid)?;
    let price = row
        .i64("TokenNumOnce")
        .filter(|&count| count > 0)
        .ok_or_else(invalid)?;
    let infinite = match row.enum_name("BoxType", "enum__Torappu_Act3D0Data_GachaBoxType") {
        Some("LIMITED") => false,
        Some("UNLIMITED") => true,
        _ => return Err(invalid()),
    };
    let list = if infinite {
        "InfinitePoolList"
    } else {
        "LimitedPoolList"
    };
    let pool = detail.dict_record(list, pool_id)
        .and_then(|pool| pool.list("PoolItemInfo"))
        .ok_or_else(invalid)?;
    let goods = pool.records()
        .map(|good| {
            let id = good.str("GoodId").ok_or_else(invalid)?;
            let reward = match good.enum_name("GoodType", "enum__Torappu_Act3D0Data_GoodType") {
                Some("NORMAL") => GoodReward::Item(
                    good.table("ItemInfo")
                        .and_then(|item| reward(package, item))
                        .ok_or_else(invalid)?,
                ),
                Some("SPECIAL") => {
                    let clue = detail.dict_record("CampItemMapInfo", id)
                        .and_then(|row| row.dict_record("ItemDict", faction))
                        .and_then(|item| item.str("Id"))
                        .ok_or_else(invalid)?;
                    GoodReward::Clue(clue.to_owned())
                }
                _ => return Err(invalid()),
            };
            let count = if infinite {
                1
            } else {
                good.i64("TotalCount").ok_or_else(invalid)?
            };
            if count < 0 {
                return Err(invalid());
            }
            let weight = good.require_i64("Weight")?;
            Ok(Good {
                id,
                category: good.require_str("Type")?,
                count,
                // 限量池 -1 表示未指定单件权重，本服按剩余库存抽取。
                weight: if !infinite && weight == -1 { 1 } else { weight.max(0) as u64 },
                reward,
            })
        })
        .collect::<RuleResult<_>>()?;
    Ok(BoxConfig {
        price,
        key: row.nonempty_str("KeyGoodId"),
        next: row.nonempty_str("NextGachaBoxInfoId"),
        infinite,
        goods,
    })
}

pub(super) fn percentages(row: Record<'_>, id: &str, pool: &str) -> BTreeMap<String, u64> {
    let configured = dict(row, "InfinitePercent")
        .find_map(|(key, entry)| (key == pool).then_some(entry))
        .and_then(|entry| entry.list("PercentDict"));
    if let Some(entries) = configured {
        return entries.records()
            .filter_map(|entry| {
                Some((
                    entry.str("Key")?.to_owned(),
                    u64::try_from(entry.i64("Value")?).ok()?,
                ))
            })
            .collect();
    }
    // PRTS「火蓝之心」第六池公布分类比例，复刻没有无限池。
    if id == ORIGINAL && pool == "gachabox6" {
        return [("典藏".into(), 55), ("珍稀".into(), 15), ("流通".into(), 30)].into();
    }
    BTreeMap::new()
}

pub(super) fn infinite_weights(
    package: &Package,
    now: i64,
    goods: &mut [Good<'_>],
) -> RuleResult {
    if goods.iter().all(|good| good.weight > 0) {
        return Ok(());
    }
    let window = package.rule_input::<dtnext_rules_drops::DropPatterns>()
        .and_then(|data| data.window(package, "gachabox6", "act3d0_zone1", now).ok())
        .or_internal("缺少火蓝之心第六池抽取样本")?;
    // 样本的龙门币面额在道具编号中，其余奖品按编号和每份数量区分。
    let mut weights = BTreeMap::new();
    let mut previous = 0;
    for (end, items) in &window.outcomes {
        let &[(index, count)] = items.as_slice() else {
            return Err(RuleError::internal("火蓝之心第六池样本不是单件奖励"));
        };
        let key = match window.items[index].strip_prefix("4001_") {
            Some(n) => ("4001", n.parse().ok().or_internal("火蓝之心龙门币面额无效")?),
            None => (window.items[index].as_str(), count),
        };
        *weights.entry(key).or_insert(0) += end - previous;
        previous = *end;
    }
    for good in goods {
        let GoodReward::Item(item) = &good.reward else {
            return Err(RuleError::internal("火蓝之心第六池配置含非物品奖励"));
        };
        good.weight = weights.remove(&(item.id.as_str(), item.count))
            .or_internal("火蓝之心第六池样本缺少该奖励")?;
    }
    RuleError::internal_if(!weights.is_empty(), "火蓝之心第六池奖励与样本不一致")
}

pub(super) fn reward(package: &Package, row: Record<'_>) -> Option<RewardBundle> {
    let id = row.nonempty_str("Id")?;
    let count = row.i64("Count").filter(|&count| count > 0)?;
    let kind = package.enum_name(ITEM_TYPE_ENUM, row.i64("Type")?)?;
    Some(RewardBundle::new(id, count, kind))
}

pub(super) fn replication(package: &Package, item_id: &str) -> Option<(i64, RewardBundle)> {
    let rows = package
        .record("replicate_table", "Replications", RERUN)?
        .list("ReplicateList")?;
    rows.records().find_map(|entry| {
        let item = entry.table("Item")?;
        if item.str("Id") != Some(item_id) {
            return None;
        }
        let cap = item.i64("Count").filter(|&value| value > 0)?;
        let token = reward(package, entry.table("ReplicateTokenItem")?)?;
        (token.item_type == "REP_COIN").then_some((cap, token))
    })
}
