use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};

use super::{check_entry, json_i64, progress, CrisisTables, MAX_CLIENT};

pub(super) const SUPPLY_TYPE: &str = "VOUCHER_MGACHA";

pub struct V1Items {
    pub items: Vec<GrantedItem>,
    pub shop: Value,
    pub boxes: Value,
}

pub fn v1_get_all_items_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
) -> RuleResult<V1Items> {
    check_entry(state)?;
    let mut root = progress::read(state, "", package.is_some());
    queue_season_boxes(package, tables, &mut root, now)?;
    let rewards = root["box"]
        .as_array()
        .or_internal("危机合约 V1 物资箱存档非法")?
        .iter()
        .map(|entry| parse_box(entry, package))
        .collect::<RuleResult<Vec<_>>>()?;
    state.try_update(|next| {
        let mut items = Vec::new();
        for reward in rewards {
            grant(next, package, reward, &mut items)?;
        }
        root["box"] = json!([]);
        progress::store(next, &root)?;
        Ok(V1Items {
            items,
            shop: root["shop"].take(),
            boxes: root["box"].take(),
        })
    })
}

fn parse_box(entry: &Value, package: Option<&Package>) -> RuleResult<RewardBundle> {
    let id = entry["id"].as_str().filter(|id| !id.is_empty());
    let count = entry["count"]
        .as_i64()
        .filter(|count| (1..=MAX_CLIENT).contains(count));
    let ty = entry["type"]
        .as_str()
        .or_else(|| package?.enum_name(ITEM_TYPE_ENUM, entry["type"].as_i64()?));
    let (Some(id), Some(count), Some(SUPPLY_TYPE)) = (id, count, ty) else {
        return Err(RuleError::internal("危机合约 V1 物资箱条目非法"));
    };
    Ok(RewardBundle::new(id, count, SUPPLY_TYPE))
}

pub(super) fn queue_season_boxes(
    package: Option<&Package>,
    tables: &CrisisTables,
    root: &mut Value,
    now: i64,
) -> RuleResult {
    let Some(package) = package else {
        return Ok(());
    };
    let active = tables.v1_season_id();
    let seasons = root["season"]
        .as_object_mut()
        .or_internal("危机合约 V1 赛季存档非法")?;
    let mut boxes = Vec::new();
    for (id, season) in seasons {
        let count = json_i64(season, "tCoin");
        if count <= 0 {
            continue;
        }
        let Some(entry) = package.record("crisis_table", "SeasonInfo", id) else {
            continue;
        };
        let ended = if *id == active {
            tables
                .v1_rules
                .reward_end_ts
                .or(tables.v1_rules.battle_end_ts)
                .is_some_and(|end| now >= end)
        } else {
            entry.i64("EndTs").is_some_and(|end| now > end)
        };
        if !ended {
            continue;
        }
        let reward = season_supply(package, entry)?;
        RuleError::internal_if(count > MAX_CLIENT, "危机合约 V1 累计行动协议超出范围")?;
        boxes.push(json!({"id":reward,"count":count,"type":SUPPLY_TYPE}));
        season["coin"] = json!(0);
        season["tCoin"] = json!(0);
    }
    if !boxes.is_empty() {
        root["box"]
            .as_array_mut()
            .or_internal("危机合约 V1 物资箱存档非法")?
            .extend(boxes);
    }
    Ok(())
}

fn season_supply<'a>(package: &Package, entry: Record<'a>) -> RuleResult<&'a str> {
    entry
        .table("CrisisRuneCoinUnlockItem")
        .filter(|item| {
            item.i64("Count") == Some(1)
                && item
                    .i64("Type")
                    .and_then(|ty| package.enum_name(ITEM_TYPE_ENUM, ty))
                    == Some(SUPPLY_TYPE)
        })
        .and_then(|item| item.str("Id"))
        .filter(|id| !id.is_empty())
        .or_internal("危机合约 V1 赛季物资定义缺失")
}

// 赛季补给与训练物资均须写入数字实例，不能落到通用发奖的旧空键。
pub(super) fn grant(
    state: &mut PlayerState,
    package: Option<&Package>,
    bundle: RewardBundle,
    items: &mut Vec<GrantedItem>,
) -> RuleResult {
    if let Some(pkg) = package {
        let ty = pkg
            .record(ITEM_TABLE, ITEMS_CONTAINER, &bundle.id)
            .and_then(|item| item.i64("ItemType"))
            .and_then(|ty| pkg.enum_name(ITEM_TYPE_ENUM, ty));
        if ty != Some(bundle.item_type.as_str())
            || pkg.contains_key(ITEM_TABLE, "ItemTimeLimit", &bundle.id) != Some(false)
        {
            return Err(RuleError::internal("危机合约 V1 物资补给类型或期限不符"));
        }
    }
    consumable::grant(state, &bundle.id, &bundle.item_type, bundle.count, -1, GrantSource::Crisis)?;
    merge_item(
        items,
        GrantedItem {
            id: bundle.id,
            count: bundle.count,
            ty: bundle.item_type,
        },
    );
    Ok(())
}
