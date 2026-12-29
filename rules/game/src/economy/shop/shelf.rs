use super::packs::gp_window_open;
use super::*;

// LS 和 GP 只保存当期账本，回拨时沿用已结算的月份。HS、CLASSIC 和 ES 按期次编号保留历史购买记录。
const SHELF_MONTH: &[&str] = &["shop", "lsResetMonth"];

pub(in super::super) fn shelf_time(state: &mut PlayerState, now: i64) -> i64 {
    let baseline = state.get_i64(&["status", "lastRefreshTs"]).unwrap_or(now).max(now);
    let (year, month, start, _) = recurring::month(baseline);
    let stored = crate::ext::ext_get_i64(state, SHELF_MONTH).unwrap_or_default();
    if stored > year * 100 + month {
        let day = crate::calendar::days_from_civil(stored / 100, stored % 100, 1);
        crate::reset::game_day_start_from_key(day)
    } else {
        now.max(start)
    }
}

fn advance_shelf(state: &mut PlayerState, now: i64) -> RuleResult<(i64, bool)> {
    let at = shelf_time(state, now);
    let (year, month, _, _) = recurring::month(at);
    let changed = crate::ext::ext_set_i64(state, SHELF_MONTH, year * 100 + month)?;
    Ok((at, changed))
}

/// 官服 playerDataDelta 显示，周/月礼包仅在新组开放且组 ID 改变时清空对应限购记录。
pub fn refresh_gp_shop(state: &mut PlayerState, tables: &ShopTables, now: i64) -> RuleResult<bool> {
    let (at, mut changed) = advance_shelf(state, now)?;
    let effective = tables.gp_at(at);
    for (group_key, sub) in GP_PERIODS {
        let group = some_or!(effective.get(group_key), continue);
        let group_id = some_or!(group.field_str("groupId"), continue);
        if group_id.is_empty() || !gp_window_open(group, if sub == "monthly" { at } else { now }) {
            continue;
        }
        let current = state
            .get_str(&["shop", "GP", sub, "curGroupId"])
            .unwrap_or_default();
        if current == group_id {
            continue;
        }
        state.set_value(
            &["shop", "GP", sub],
            json!({ "curGroupId": group_id, "info": [] }),
        )?;
        changed = true;
    }
    Ok(changed)
}

pub(crate) fn active_unlocked_low_groups(
    state: &mut PlayerState,
    tables: &ShopTables,
    now: i64,
) -> Vec<String> {
    let now = shelf_time(state, now);
    let low = tables.low_at(now);
    if shop_window_ended(&low, now) {
        return Vec::new();
    }
    let Some(group) = state.get_str(&["shop", "LS", "curGroupId"]) else {
        return Vec::new();
    };
    let Some(groups) = low.field_array("groups") else {
        return Vec::new();
    };
    let Some(end) = groups
        .iter()
        .position(|id| id.as_str() == Some(group.as_str()))
    else {
        return Vec::new();
    };
    groups
        .iter()
        .take(end + 1)
        .skip(1)
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// 官服 getLowGoodList 的 playerDataDelta 在换期时清空购买记录和累计消费。
/// 首组 ID 中 _Group_ 之前的部分是期次，过期载荷不能触发轮转。
pub fn refresh_ls_shop(state: &mut PlayerState, tables: &ShopTables, now: i64) -> RuleResult<bool> {
    let (now, changed) = advance_shelf(state, now)?;
    let effective = tables.low_at(now);
    if availability::low_catalog(&effective, now).is_err() {
        return Ok(changed);
    }
    let group_id = effective["groups"][0].str_or_empty();
    let shop_id = group_id.split_once("_Group_").map(|(id, _)| id)
        .filter(|id| !id.is_empty()).or_internal("资质凭证首组缺少期次")?;
    let cur_shop = state
        .get_str(&["shop", "LS", "curShopId"])
        .unwrap_or_default();
    let cur_group = state
        .get_str(&["shop", "LS", "curGroupId"])
        .unwrap_or_default();
    // curGroupId 是本期已解锁组；同一期升级分组不能清空消费与购买记录。
    if cur_shop == shop_id {
        if effective["groups"]
            .array_items()
            .any(|id| id.as_str() == Some(cur_group.as_str()))
        {
            return Ok(changed);
        }
        let spent = state.get_i64_or_zero(&["shop", "LS", "lggCostTotal"]);
        let restored =
            availability::eligible_group(state, &effective, now, spent).unwrap_or(group_id);
        state.set_value(&["shop", "LS", "curGroupId"], json!(restored))?;
        return Ok(true);
    }
    state.set_value(&["shop", "LS", "curShopId"], json!(shop_id))?;
    state.set_value(&["shop", "LS", "curGroupId"], json!(group_id))?;
    state.set_value(&["shop", "LS", "info"], json!([]))?;
    state.set_value(&["shop", "LS", "lggCostTotal"], json!(0))?;
    Ok(true)
}
