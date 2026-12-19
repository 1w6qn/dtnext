use serde_json::{Value, json};

use crate::calendar::{civil_from_days, days_from_civil};

pub(super) const FILE: &str = "local-low-shelf.json";

pub(super) fn bundled() -> Result<Value, crate::RuleError> {
    const DATA: &[u8] = include_bytes!("../../../../../data/shop/local-low-shelf.json");
    dtnext_json::from_slice(DATA)
        .map_err(|error| crate::RuleError::internal(format!("invalid bundled Green Certificate shelf: {error}")))
}

// Civil days in the store cross their in-game boundary at 04:00 China time.
const MONTH_OFFSET: i64 = 4 * 3600;
const DAY: i64 = 86_400;

pub(super) fn catalog(config: &Value, now: i64) -> Option<Value> {
    let tiers = config.get("tiers")?.as_array()?;
    let items = config.get("items")?.as_array()?;
    if tiers.is_empty() || items.is_empty() {
        return None;
    }
    let (year, month, _) = civil_from_days(now.checked_add(MONTH_OFFSET)?.div_euclid(DAY));
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    let end = days_from_civil(next_year, next_month, 1).checked_mul(DAY)?
        .checked_sub(MONTH_OFFSET + 1)?;
    let period = format!("dtnextLocalLS_{year}_{month:02}");
    let groups: Vec<_> = (1..=tiers.len()).map(|n| format!("{period}_Group_{n}")).collect();
    let mut group_info = Vec::new();
    let mut prior = -1;
    for (group, cost) in groups.iter().zip(tiers) {
        let cost = cost.as_i64()?;
        if cost <= prior || (prior == -1 && cost != 0) {
            return None;
        }
        prior = cost;
        group_info.push(json!({"groupId":group, "lggThreshold":cost}));
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut goods = Vec::new();
    for raw in items {
        let mut row = raw.as_object()?.clone();
        let tier = usize::try_from(row.remove("tier")?.as_u64()?).ok()?;
        let group = groups.get(tier.checked_sub(1)?)?;
        let slot = row.get("slotId")?.as_i64().filter(|v| *v > 0)?;
        row.get("price")?.as_i64().filter(|v| *v > 0)?;
        row.get("availCount")?.as_i64().filter(|v| *v > 0)?;
        raw.get("item")?.get("count")?.as_i64().filter(|v| *v > 0)?;
        let id = format!("LS_{period}_{tier}_{slot}");
        if !ids.insert(id.clone()) {
            return None;
        }
        let name = row.get("displayName")?.as_str().filter(|name| !name.is_empty())?;
        row.insert("displayName".into(), json!(format!("【本机】{name}")));
        row.insert("goodId".into(), json!(id));
        row.insert("groupId".into(), json!(group));
        goods.push(Value::Object(row));
    }
    Some(json!({"type":1, "shopEndTime":end, "groups":groups, "groupsInfo":group_info,
                "newFlag":[], "goodList":goods}))
}
