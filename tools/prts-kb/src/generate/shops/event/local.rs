use super::{entries, goods, Edition, Offer, Sheet};
use serde_json::{json, Map, Value};
use std::{collections::BTreeSet, iter::Peekable, slice::Iter};

pub(super) fn belongs_to(shop: &Value, edition: &Edition) -> bool {
    let prefix = format!("local_{}_", edition.id);
    let mut groups = entries(&shop["shopGroup"]).peekable();
    groups.peek().is_some()
        && groups.all(|group| {
            group["shopGroupId"]
                .as_str()
                .is_some_and(|id| id.starts_with(&prefix))
        })
}

pub(super) fn preserves_goods(previous: &Value, replacement: &Value) -> bool {
    good_ids(previous).is_subset(&good_ids(replacement))
        && entries(&previous["shopGroup"]).all(|group| {
            let Some(id) = group["shopGroupId"].as_str() else {
                return false;
            };
            let next = &replacement["shopGroup"][id];
            entries(&group["shopGood"]).all(|good| {
                let Some(id) = good["goodId"].as_str() else {
                    return false;
                };
                let updated = &next["shopGood"][id];
                ["goodType", "price", "item", "availCount", "progressGoodId"]
                    .into_iter()
                    .all(|field| good[field] == updated[field])
                    && good["progressGoodId"]
                        .as_str()
                        .is_none_or(|pid| group["progressGoods"][pid] == next["progressGoods"][pid])
            })
        })
}

fn good_ids(shop: &Value) -> BTreeSet<&str> {
    goods(shop)
        .filter_map(|good| good["goodId"].as_str())
        .collect()
}

fn group_label(s: &str) -> Option<&'static str> {
    match s.trim() {
        "金色阶段" => Some("gold"),
        "紫色阶段" => Some("purple"),
        "灰色阶段" => Some("grey"),
        _ => None,
    }
}

fn bundle(row: &Offer) -> Value {
    json!({"id": row.it.id, "count": row.count, "type": row.it.ty})
}

pub(super) fn build(edition: &Edition, coin: &str, sheet: &Sheet) -> Option<Value> {
    // 客户端原样回传 goodId。用稳定标识避免新增商品改变已发布的 ID。
    if sheet.title.trim().is_empty() || sheet.title == "活动商店" || sheet.title.contains("[[")
    {
        return None;
    }
    let mut groups = Map::new();
    let mut sort = 0;
    for (i, group) in sheet.groups.iter().enumerate() {
        let label = group_label(&group.name)?;
        let gid = format!("local_{}_{}", edition.id, label);
        if groups.contains_key(&gid) || group.rows.is_empty() {
            return None;
        }
        let mut goods = Map::new();
        let mut progress = Map::new();
        let mut rows = group.rows.iter().peekable();
        while let Some(row) = rows.next() {
            sort += 1;
            let kind = if row.step.is_some() {
                "steps"
            } else if row.avail < 0 {
                "repeat"
            } else {
                "stock"
            };
            let identifier = format!("{}_{}_{}_{}", gid, row.it.id, row.count, kind);
            if goods.contains_key(&identifier) {
                return None;
            }
            let object = if row.step.is_some() {
                let pid = format!("{identifier}_steps");
                progress.insert(pid.clone(), progress_steps(row, &mut rows)?);
                json!({
                    "goodId": identifier, "sortId": sort, "goodType": "PROGRESS",
                    "item": null, "progressGoodId": pid, "price": 0, "availCount": 0
                })
            } else {
                json!({
                    "goodId": identifier, "sortId": sort, "goodType": "NORMAL", "item": bundle(row),
                    "progressGoodId": null, "price": row.price, "availCount": row.avail
                })
            };
            goods.insert(identifier, object);
        }
        groups.insert(
            gid.clone(),
            json!({
                "shopGroupId": gid, "sortId": i+1, "preGroup": null, "lockDesc": null,
                "shopGood": goods, "progressGoods": progress
            }),
        );
    }
    if groups.is_empty() {
        return None;
    }
    Some(json!({
        "shopId": edition.shop, "shopName": sheet.title, "type": "SHOP_RARITY_GROUP",
        "price": {"id": coin, "count": 1, "type": "ACTIVITY_ITEM"}, "shopGroup": groups
    }))
}

fn progress_steps<'a>(mut row: &'a Offer, rows: &mut Peekable<Iter<'a, Offer>>) -> Option<Value> {
    let mut steps = Vec::new();
    loop {
        let order = steps.len() + 1;
        if row.step != Some(order as i64) || row.avail != 1 {
            return None;
        }
        steps.push(json!({
            "order": order, "price": row.price, "displayName": row.it.name, "item": bundle(row)
        }));
        let Some(next) = rows.next_if(|r| r.step.is_some() && r.step != Some(1)) else {
            return Some(Value::Array(steps));
        };
        row = next;
    }
}
