use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use super::data::AutoChessData;
use crate::{RewardBundle, RuleError, TemplateShopTables};

const ROOT: &str = "autochessPerm";
const MAX_COUNT: i64 = i32::MAX as i64;
const GOOD_TYPE: &str = "enum__Torappu_UI_TemplateShop_TemplateShopData_GoodType";

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    template_shop: Option<&TemplateShopTables>,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let shop_id = required_string(args, "shopId")?;
    let (shop, path) = resolve_shop(data, template_shop, shop_id, now)?;
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let mut entry = shop_entry(state.get(&path))?;
    if action == "getGoodList" {
        let next_sync_time = shop
            .get("shopGroup")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|groups| groups.values())
            .filter_map(|group| group.get("startTime").and_then(Value::as_i64))
            .filter(|start| *start > now)
            .min()
            .unwrap_or(-1);
        state.set_value(&path, Value::Object(entry))?;
        return Ok(json!({"data": shop, "nextSyncTime": next_sync_time}));
    }
    check_window(&shop, now)?;
    match action {
        "buyGood" => {
            let good_id = required_string(args, "goodId")?;
            let count = args
                .get("count")
                .and_then(Value::as_i64)
                .filter(|count| (1..=MAX_COUNT).contains(count))
                .ok_or_else(|| RuleError::bad_request("购买数量必须为正 Int32"))?;
            let (group_id, group, good) = find_good(&shop, good_id)?;
            check_group(package, &entry, &shop, group_id, now)?;
            let (price, reward) = match enum_name(package, good.get("goodType"), GOOD_TYPE)? {
                "NORMAL" => {
                    let bought = bought_count(&entry, good_id);
                    let total = bought
                        .checked_add(count)
                        .filter(|total| *total <= MAX_COUNT)
                        .ok_or_else(|| RuleError::bad_request("商品购买次数溢出"))?;
                    let limit = good
                        .get("availCount")
                        .and_then(Value::as_i64)
                        .ok_or_else(|| RuleError::internal("卫戍商店限购配置缺失"))?;
                    if limit > 0 && total > limit {
                        return Err(RuleError::bad_request("商品剩余数量不足"));
                    }
                    let price = checked_product(configured_price(good)?, count)?;
                    let reward = item_reward(package, required_value(good, "item")?, count)?;
                    let records = entry
                        .get_mut("info")
                        .and_then(Value::as_array_mut)
                        .expect("validated shop info");
                    if let Some(record) = records
                        .iter_mut()
                        .find(|record| record.get("id").and_then(Value::as_str) == Some(good_id))
                    {
                        record["count"] = json!(total);
                    } else {
                        records.push(json!({"id": good_id, "count": total}));
                    }
                    (price, reward)
                }
                "PROGRESS" => {
                    if count != 1 {
                        return Err(RuleError::bad_request("阶梯商品每次只能购买一档"));
                    }
                    let progress_id = required_string(good, "progressGoodId")?;
                    let tiers = group
                        .get("progressGoods")
                        .and_then(|tiers| tiers.get(progress_id))
                        .and_then(Value::as_array)
                        .filter(|tiers| !tiers.is_empty())
                        .ok_or_else(|| RuleError::internal("卫戍商店阶梯配置缺失"))?;
                    let (order, consumed) = progress_state(&entry, progress_id)?;
                    if consumed != 0 {
                        return Err(RuleError::bad_request("阶梯商品已售罄"));
                    }
                    let mut orders = BTreeSet::new();
                    for tier in tiers {
                        let order = positive_integer(tier, "order")?;
                        if !orders.insert(order) {
                            return Err(RuleError::internal("卫戍商店阶梯序号重复"));
                        }
                    }
                    let tier = tiers
                        .iter()
                        .find(|tier| tier.get("order").and_then(Value::as_i64) == Some(order))
                        .ok_or_else(|| RuleError::internal("卫戍商店当前阶梯配置缺失"))?;
                    let next_order = orders
                        .range((std::ops::Bound::Excluded(order), std::ops::Bound::Unbounded))
                        .next()
                        .copied();
                    let price = configured_price(tier)?;
                    let reward = item_reward(package, required_value(tier, "item")?, 1)?;
                    entry
                        .get_mut("progressInfo")
                        .and_then(Value::as_object_mut)
                        .expect("validated shop progress")
                        .insert(
                            progress_id.to_owned(),
                            json!({
                                "order": next_order.unwrap_or(order),
                                "count": i64::from(next_order.is_none()),
                            }),
                        );
                    (price, reward)
                }
                _ => return Err(RuleError::internal("卫戍商店商品类型不支持")),
            };
            // HandlerBuyRequest (RVA 0x1788700) compares price * count with curShop.coin.
            let coin = entry["coin"].as_i64().expect("validated shop coin");
            if coin < price {
                return Err(RuleError::bad_request("卫戍商店认证不足"));
            }
            let coin_used = entry["coinUsed"]
                .as_i64()
                .and_then(|used| used.checked_add(price))
                .filter(|used| *used <= MAX_COUNT)
                .ok_or_else(|| RuleError::bad_request("卫戍商店累计消费溢出"))?;
            let mut next = state.fork();
            let items = grant_rewards(&mut next, package, data, now, &[reward])?;
            entry.insert("coin".to_owned(), json!(coin - price));
            entry.insert("coinUsed".to_owned(), json!(coin_used));
            next.set_value(&path, Value::Object(entry))?;
            *state = next;
            Ok(json!({"itemList": items, "pushMessage": []}))
        }
        "recvAccumulativePrize" => {
            let prizes = shop
                .get("accumulativePrizeGoods")
                .and_then(Value::as_object)
                .ok_or_else(|| RuleError::internal("卫戍商店累计消费奖励目录缺失"))?;
            let used = entry["coinUsed"]
                .as_i64()
                .expect("validated shop coin used");
            let received = entry["mainRewardRecv"]
                .as_array()
                .expect("validated shop rewards");
            let mut available = Vec::new();
            for (id, prize) in prizes {
                let required = nonnegative_integer(prize, "costTotal")?;
                if used < required
                    || received
                        .iter()
                        .any(|value| value.as_str() == Some(id.as_str()))
                {
                    continue;
                }
                let reward = RewardBundle::new(
                    required_string(prize, "itemId")?,
                    positive_integer(prize, "count")?,
                    enum_name(package, prize.get("itemType"), crate::item::ITEM_TYPE_ENUM)?,
                );
                available.push((required, id, reward));
            }
            available.sort_by(|left, right| (left.0, left.1).cmp(&(right.0, right.1)));
            if available.is_empty() {
                return Ok(json!({"itemList": [], "pushMessage": []}));
            }
            let rewards: Vec<RewardBundle> =
                available.iter().map(|entry| entry.2.clone()).collect();
            let mut next = state.fork();
            let items = grant_rewards(&mut next, package, data, now, &rewards)?;
            let received = entry
                .get_mut("mainRewardRecv")
                .and_then(Value::as_array_mut)
                .expect("validated shop rewards");
            received.extend(available.into_iter().map(|(_, id, _)| json!(id)));
            next.set_value(&path, Value::Object(entry))?;
            *state = next;
            Ok(json!({"itemList": items, "pushMessage": []}))
        }
        _ => Err(RuleError::bad_request("未知卫戍商店操作")),
    }
}

fn resolve_shop(
    data: &AutoChessData,
    tables: Option<&TemplateShopTables>,
    shop_id: &str,
    now: i64,
) -> Result<(Value, Vec<String>), RuleError> {
    if data.shared.get("permShopId").and_then(Value::as_str) == Some(shop_id) {
        let tables = tables.ok_or_else(|| RuleError::internal("卫戍常规商店目录未加载"))?;
        let shop = tables.get_good_list(shop_id, now).map_err(|_| {
            RuleError::internal(format!("正式模板商店目录缺少卫戍常规商店 {shop_id}"))
        })?;
        return Ok((
            shop.data,
            vec![ROOT.to_owned(), "shop".to_owned(), "permShop".to_owned()],
        ));
    }
    let versions = data
        .versions
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍版本目录无效"))?;
    let mut selected: Option<((i64, i64, &str), &Value)> = None;
    for (version_id, version) in versions {
        let Some(activity_id) = version.get("activityId").and_then(Value::as_str) else {
            continue;
        };
        let Some(shop) = data
            .season(activity_id, version_id)
            .and_then(|season| season.get("seasonShop"))
        else {
            continue;
        };
        if shop.get("shopId").and_then(Value::as_str) != Some(shop_id) {
            continue;
        }
        let start = version
            .get("startTime")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let order = (
            start,
            version.get("sortId").and_then(Value::as_i64).unwrap_or(0),
            version_id.as_str(),
        );
        if start <= now
            && selected
                .as_ref()
                .map_or(true, |(previous, _)| order > *previous)
        {
            selected = Some((order, shop));
        }
    }
    let (_, shop) = selected.ok_or_else(|| RuleError::bad_request("未知或尚未开放的卫戍商店"))?;
    // PC GetCurShop (RVA 0x28e96e0) passes shopId directly to seasonShop.TryGetValue.
    Ok((
        shop.clone(),
        vec![
            ROOT.to_owned(),
            "shop".to_owned(),
            "seasonShop".to_owned(),
            shop_id.to_owned(),
        ],
    ))
}

fn shop_entry(value: Option<Value>) -> Result<Map<String, Value>, RuleError> {
    let mut entry = match value {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(entry)) => entry,
        _ => return Err(RuleError::internal("卫戍商店存档必须是对象")),
    };
    entry.entry("coin").or_insert(json!(0));
    if entry.get("coinUsed").map_or(true, Value::is_null) {
        entry.insert("coinUsed".to_owned(), json!(0));
    }
    for name in ["coin", "coinUsed"] {
        if !entry
            .get(name)
            .and_then(Value::as_i64)
            .is_some_and(|value| (0..=MAX_COUNT).contains(&value))
        {
            return Err(RuleError::internal("卫戍商店余额或累计消费无效"));
        }
    }
    for (name, default) in [
        ("info", json!([])),
        ("progressInfo", json!({})),
        ("mainRewardRecv", json!([])),
    ] {
        if entry.get(name).map_or(true, Value::is_null) {
            entry.insert(name.to_owned(), default);
        }
    }
    let info = entry["info"]
        .as_array()
        .ok_or_else(|| RuleError::internal("卫戍商店购买记录无效"))?;
    let mut ids = BTreeSet::new();
    for record in info {
        let id = required_string(record, "id")?;
        if !ids.insert(id)
            || !record
                .get("count")
                .and_then(Value::as_i64)
                .is_some_and(|value| (0..=MAX_COUNT).contains(&value))
        {
            return Err(RuleError::internal("卫戍商店购买次数无效或重复"));
        }
    }
    entry["progressInfo"]
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍商店阶梯记录无效"))?;
    let received = entry["mainRewardRecv"]
        .as_array()
        .ok_or_else(|| RuleError::internal("卫戍商店累计领奖记录无效"))?;
    if received
        .iter()
        .any(|value| value.as_str().map_or(true, str::is_empty))
    {
        return Err(RuleError::internal("卫戍商店累计领奖编号无效"));
    }
    Ok(entry)
}

fn find_good<'a>(
    shop: &'a Value,
    good_id: &str,
) -> Result<(&'a str, &'a Value, &'a Value), RuleError> {
    let groups = shop
        .get("shopGroup")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("卫戍商店分组目录缺失"))?;
    let mut found = None;
    for (group_id, group) in groups {
        if let Some(good) = group.get("shopGood").and_then(|goods| goods.get(good_id)) {
            if found.is_some() {
                return Err(RuleError::internal("卫戍商店商品编号重复"));
            }
            found = Some((group_id.as_str(), group, good));
        }
    }
    found.ok_or_else(|| RuleError::bad_request("未知卫戍商店商品"))
}

fn check_group(
    package: &Package,
    entry: &Map<String, Value>,
    shop: &Value,
    group_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let group = &shop["shopGroup"][group_id];
    check_window(group, now)?;
    let Some(previous) = group
        .get("preGroup")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let group = shop
        .get("shopGroup")
        .and_then(|groups| groups.get(previous))
        .ok_or_else(|| RuleError::internal("卫戍商店前置分组缺失"))?;
    let goods = group
        .get("shopGood")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("卫戍商店前置商品缺失"))?;
    for (id, good) in goods {
        let complete = if enum_name(package, good.get("goodType"), GOOD_TYPE)? == "PROGRESS" {
            let progress_id = required_string(good, "progressGoodId")?;
            let tiers = group
                .get("progressGoods")
                .and_then(|tiers| tiers.get(progress_id))
                .and_then(Value::as_array)
                .ok_or_else(|| RuleError::internal("卫戍商店前置阶梯缺失"))?;
            let last = tiers
                .iter()
                .filter_map(|tier| tier.get("order").and_then(Value::as_i64))
                .max()
                .ok_or_else(|| RuleError::internal("卫戍商店前置阶梯为空"))?;
            let (order, consumed) = progress_state(entry, progress_id)?;
            order == last && consumed == 1
        } else {
            let limit = good
                .get("availCount")
                .and_then(Value::as_i64)
                .ok_or_else(|| RuleError::internal("卫戍商店前置限购缺失"))?;
            limit <= 0 || bought_count(entry, id) >= limit
        };
        if !complete {
            return Err(RuleError::bad_request("卫戍商店前置分组尚未兑换完毕"));
        }
    }
    Ok(())
}

fn bought_count(entry: &Map<String, Value>, good_id: &str) -> i64 {
    entry["info"]
        .as_array()
        .expect("validated shop info")
        .iter()
        .find(|record| record.get("id").and_then(Value::as_str) == Some(good_id))
        .and_then(|record| record.get("count"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn progress_state(entry: &Map<String, Value>, id: &str) -> Result<(i64, i64), RuleError> {
    let Some(record) = entry["progressInfo"].get(id) else {
        return Ok((1, 0));
    };
    let order = positive_integer(record, "order")?;
    let consumed = record
        .get("count")
        .and_then(Value::as_i64)
        .filter(|count| (0..=1).contains(count))
        .ok_or_else(|| RuleError::internal("卫戍商店阶梯购买状态无效"))?;
    Ok((order, consumed))
}

fn grant_rewards(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<Value>, RuleError> {
    for reward in rewards
        .iter()
        .filter(|reward| reward.item_type == "AUTOCHESS_SKIN")
    {
        let skin = data
            .shared
            .get("skinDataDict")
            .and_then(|skins| skins.get(&reward.id))
            .ok_or_else(|| RuleError::internal("卫戍终端主题定义缺失"))?;
        if reward.count != 1 || skin.get("id").and_then(Value::as_str) != Some(reward.id.as_str()) {
            return Err(RuleError::internal("卫戍终端主题奖励配置无效"));
        }
        if skin
            .get("skinStartTime")
            .and_then(Value::as_i64)
            .is_some_and(|start| start > now)
        {
            return Err(RuleError::bad_request("卫戍终端主题尚未开放"));
        }
        if let Some(owned) = state.get(&[ROOT, "skins", &reward.id]) {
            if !owned.is_object() {
                return Err(RuleError::internal("卫戍终端主题存档无效"));
            }
        }
    }
    let mut items = Vec::new();
    for reward in rewards {
        if reward.item_type == "AUTOCHESS_SKIN" {
            if !state.contains(&[ROOT, "skins", &reward.id]) {
                state.set_value(
                    &[ROOT, "skins", &reward.id],
                    json!({"unlockTs": now, "voiceLan": 0}),
                )?;
            }
            items.push(json!({"id": reward.id, "type": reward.item_type, "count": 1}));
        } else {
            items.extend(crate::template_shop::grant_template_rewards(
                state,
                Some(package),
                now,
                std::slice::from_ref(reward),
            )?);
        }
    }
    Ok(items)
}

fn item_reward(
    package: &Package,
    item: &Value,
    multiplier: i64,
) -> Result<RewardBundle, RuleError> {
    Ok(RewardBundle::new(
        required_string(item, "id")?,
        checked_product(positive_integer(item, "count")?, multiplier)?,
        enum_name(package, item.get("type"), crate::item::ITEM_TYPE_ENUM)?,
    ))
}

fn check_window(value: &Value, now: i64) -> Result<(), RuleError> {
    if value
        .get("startTime")
        .and_then(Value::as_i64)
        .is_some_and(|start| start > now)
        || value
            .get("endTime")
            .and_then(Value::as_i64)
            .is_some_and(|end| end > 0 && now >= end)
    {
        return Err(RuleError::bad_request("卫戍商店或分组尚未开放或已结束"));
    }
    Ok(())
}

fn enum_name<'a>(
    package: &'a Package,
    value: Option<&'a Value>,
    name: &str,
) -> Result<&'a str, RuleError> {
    value
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .or_else(|| {
            value
                .and_then(Value::as_i64)
                .and_then(|value| package.enum_name(name, value))
        })
        .ok_or_else(|| RuleError::internal("卫戍商店枚举配置缺失或未知"))
}

fn required_value<'a>(value: &'a Value, name: &str) -> Result<&'a Value, RuleError> {
    value
        .get(name)
        .ok_or_else(|| RuleError::internal(format!("卫戍商店配置缺少 {name}")))
}

fn required_string<'a>(value: &'a Value, name: &str) -> Result<&'a str, RuleError> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少有效 {name}")))
}

fn nonnegative_integer(value: &Value, name: &str) -> Result<i64, RuleError> {
    value
        .get(name)
        .and_then(Value::as_i64)
        .filter(|value| (0..=MAX_COUNT).contains(value))
        .ok_or_else(|| RuleError::internal(format!("卫戍商店 {name} 配置无效")))
}

fn positive_integer(value: &Value, name: &str) -> Result<i64, RuleError> {
    let value = nonnegative_integer(value, name)?;
    if value == 0 {
        return Err(RuleError::internal(format!("卫戍商店 {name} 必须为正数")));
    }
    Ok(value)
}

fn configured_price(value: &Value) -> Result<i64, RuleError> {
    nonnegative_integer(value, "price")
}

fn checked_product(value: i64, multiplier: i64) -> Result<i64, RuleError> {
    value
        .checked_mul(multiplier)
        .filter(|value| (0..=MAX_COUNT).contains(value))
        .ok_or_else(|| RuleError::bad_request("卫戍商店数量或总价溢出"))
}
