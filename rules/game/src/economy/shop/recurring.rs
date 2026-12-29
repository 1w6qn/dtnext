use super::*;
use dtnext_rules_core::calendar::{civil_from_days, days_from_civil};
use dtnext_rules_core::item::item_type_name;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

mod exchange;
mod extra;
mod offers;
mod packs;

pub(super) use offers::NativeOffers;

const DAY: i64 = 86400;

pub(super) fn bind(t: &mut ShopTables, pkg: &Package) -> RuleResult {
    retain_exchange_goods(t, pkg);
    packs::bind(t, pkg);
    retain_furniture(t, pkg)?;
    packs::bind_conditions(t, pkg);
    NativeOffers::load(t, pkg)?.merge_into(t);
    bind_restocks(t, pkg);
    t.extra = extra::catalog(t, pkg);
    Ok(())
}

pub(super) fn month(now: i64) -> (i64, i64, i64, i64) {
    let (y, m, _) = civil_from_days(crate::reset::game_day_key(now));
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (
        y,
        m,
        crate::reset::game_day_start_from_key(days_from_civil(y, m, 1)),
        crate::reset::game_day_start_from_key(days_from_civil(ny, nm, 1)).saturating_sub(1),
    )
}

fn date(s: &str) -> Option<i64> {
    let (s, hour) = match s.split_once(' ') {
        Some((day, time)) => (day, i64::from(time.strip_suffix(":00")?.parse::<u8>().ok()?)),
        None => (s, 4),
    };
    let mut p = s.split('-');
    let d = days_from_civil(
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    );
    d.checked_mul(DAY)?.checked_add((hour - 8) * 3600)
}

fn grantable(pkg: &Package, item: &Value) -> bool {
    let (Some(id), Some(ty)) = (item.field_str("id"), item.field_str("type")) else {
        return false;
    };
    match ty {
        "CHAR" => pkg.character(id).is_some(),
        "CHAR_SKIN" => skin_exists(Some(pkg), id),
        "PLAYER_AVATAR" | "STICKER" | "AUTOCHESS_SKIN" => {
            dtnext_rules_core::gallery::item_definition(pkg, ty, id).is_some()
        }
        _ => item_type_name(pkg, id).as_deref() == Some(ty),
    }
}

fn reward(pkg: &Package, id: &str, qty: i64) -> Option<RewardBundle> {
    (qty > 0).then_some(())?;
    Some(RewardBundle::new(id, qty, item_type_name(pkg, id)?))
}

fn rewards<'a>(
    pkg: &Package,
    items: impl Iterator<Item = (&'a String, &'a Value)>,
) -> Option<Vec<RewardBundle>> {
    items
        .map(|(id, count)| reward(pkg, id, count.as_i64()?))
        .collect()
}

fn item_name<'a>(pkg: &'a Package, id: &str) -> Option<&'a str> {
    pkg.record(
        dtnext_rules_core::tables::ITEM_TABLE,
        dtnext_rules_core::tables::ITEMS_CONTAINER,
        id,
    )?
    .nonempty_str("Name")
}

fn char_name<'a>(pkg: &'a Package, id: &str) -> Option<&'a str> {
    pkg.character(id)?
        .nonempty_str("Name")
}

fn retain_exchange_goods(t: &mut ShopTables, pkg: &Package) {
    for catalog in [
        &mut t.low,
        &mut t.high,
        &mut t.classic,
        &mut t.extra,
        &mut t.rep,
        &mut t.epgs,
    ] {
        if let Some(goods) = catalog["goodList"].as_array_mut() {
            goods.retain(|r| {
                r.field_str("progressGoodId").is_some_and(|s| !s.is_empty())
                    || grantable(pkg, &r["item"])
            });
        }
    }
}

fn retain_furniture(t: &mut ShopTables, pkg: &Package) -> RuleResult {
    let furniture = crate::load_furniture_index(pkg)?;
    if let Some(rows) = t.furni["goods"].as_array_mut() {
        rows.retain(|r| {
            r.field_str("furniId")
                .is_some_and(|id| furniture.contains(id))
        })
    }
    let known: BTreeSet<_> = t.furni["goods"]
        .array_items()
        .filter_map(|r| r.field_str("goodId").map(str::to_owned))
        .collect();
    if let Some(rows) = t.furni["groups"].as_array_mut() {
        rows.retain(|r| {
            r["goodList"]
                .array_items()
                .all(|g| g.field_str("goodId").is_some_and(|id| known.contains(id)))
                && r["eventGoodList"].array_items().all(|g| {
                    g.field_str("furniId")
                        .is_some_and(|id| furniture.contains(id))
                })
        })
    }
    Ok(())
}

// 目录、交易和 LS 购买记录共享同一月期编号，首期为 2019 年 5 月。
pub(super) fn low(pattern: &Value, now: i64) -> Value {
    let (year, month, _, end) = month(now);
    let issue = (year - 2019) * 12 + month - 4;
    if issue < 1 {
        return json!({});
    }
    let period = format!("lggShdShopnumber{issue}");
    let groups: Vec<_> = (1..=3).map(|i| format!("{period}_Group_{i}")).collect();
    let rows: Vec<_> = pattern["goodList"]
        .array_items()
        .filter_map(|row| low_good(row, &period, &groups, now))
        .collect();
    let thresholds = [0, 1490, 11990];
    let gates: Vec<_> = groups
        .iter()
        .zip(thresholds)
        .map(|(group, threshold)| json!({"groupId": group, "lggThreshold": threshold}))
        .collect();
    json!({
        "type": 1, "shopEndTime": end, "groups": groups, "groupsInfo": gates,
        "goodList": rows, "newFlag": [],
    })
}

fn low_good(pattern: &Value, period: &str, groups: &[String], now: i64) -> Option<Value> {
    let suffix = |key| {
        pattern
            .field_str(key)?
            .rsplit('_')
            .next()?
            .parse::<usize>()
            .ok()
    };
    let group = suffix("groupId").filter(|i| (1..=groups.len()).contains(i))?;
    pattern.field_i64("slotId").filter(|slot| *slot > 0)?;
    let serial = suffix("goodId")?;
    let mut row = pattern.clone();
    row["goodId"] = json!(format!("LS_{period}_{serial}"));
    row["groupId"] = json!(groups[group - 1]);
    if now < 1_793_505_600 && group == 2 {
        match row["item"]["id"].as_str() {
            Some("30073" | "30083" | "30093") => row["availCount"] = json!(15),
            Some("30103") => row["availCount"] = json!(10),
            _ => {}
        }
    }
    Some(row)
}

fn bind_restocks(t: &mut ShopTables, pkg: &Package) {
    let mut ids = BTreeMap::new();
    if let Some(rows) = t.rep["goodList"].as_array_mut() {
        for r in rows.iter_mut() {
            if let (Some(item), Some(id)) = (r["item"].field_str("id"), r.field_str("goodId")) {
                ids.insert(item.to_owned(), id.to_owned());
                r["availCount"] = json!(0);
            }
        }
    }
    let mut increases = Vec::new();
    for (activity, stock) in t.exchange_facts["repRestock"].object_entries() {
        let Some(start) = pkg
            .activity_info(activity)
            .and_then(|r| r.i64("StartTime"))
            .filter(|v| *v > 0)
        else {
            continue;
        };
        let mut goods = Map::new();
        for (item, quantity) in [("4003", 20), ("4001", 15), ("2004", 20), ("3303", 20)]
            .into_iter()
            .chain(stock.array_items().filter_map(|s| Some((s.as_str()?, 4))))
        {
            if let Some(id) = ids.get(item) {
                goods.insert(id.clone(), json!(quantity));
            }
        }
        increases.push(json!({"startTime":start,"goods":goods}));
    }
    t.rep["stockIncreases"] = Value::Array(increases)
}
