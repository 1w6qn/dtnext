use std::collections::BTreeSet;
use std::sync::OnceLock;

use dtnext_data::Package;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use super::data::AutoChessData;
use crate::rewards::RewardGrants;
use crate::shop_goods::ShopRewards;
use crate::{RewardBundle, RuleError, ShopPreview};

const ROOT: &str = "autochessPerm";
const MAX_COUNT: i64 = i32::MAX as i64;
const GOOD_TYPE: &str = "enum__Torappu_UI_TemplateShop_TemplateShopData_GoodType";
const PERMANENT_ID: &str = "shop_autochess_permanent";
const PERMANENT_STATE: [&str; 3] = [ROOT, "shop", "permShop"];

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    template_shop: Option<&impl ShopPreview>,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let shop_id = required_string(args, "shopId")?;
    let (shop, path) = resolve_shop(data, template_shop, shop_id, now)?;
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let mut entry = shop_entry(state.get(&path))?;
    let permanent = path == PERMANENT_STATE;
    let wallet = active_season_shop(data, now)
        .and_then(|season_shop| season_shop.get("shopId").and_then(Value::as_str))
        .map(season_balance_path);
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
        if permanent {
            entry["coin"] = json!(wallet.map_or(Ok(0), |wallet| stored_balance(state, &wallet))?);
        }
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
            if permanent && owns_cosmetic(state, &reward) {
                return Err(RuleError::bad_request("已拥有该商品"));
            }
            // 2.7.92 的两家商店各从自己的 curShop.coin 显示余额。
            let wallet_path = if permanent {
                Some(wallet.ok_or_else(|| RuleError::bad_request("当前没有可用的卫戍认证"))?)
            } else {
                None
            };
            let coin = match wallet_path {
                Some(wallet) => stored_balance(state, &wallet)?,
                None => entry["coin"].as_i64().expect("validated shop coin"),
            };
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
            if let Some(wallet) = wallet_path {
                next.set_value(&wallet, json!(coin - price))?;
            }
            sync_permanent_balance(&mut next, data, now)?;
            if price > 0 && data.regulation_open(package, now)
                && (permanent || wallet.is_some_and(|path| path[3] == shop_id))
            {
                super::medals::record_perm_spend(
                    &mut next, package, now, super::data::ACTIVITY_ID, price,
                )?;
            }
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
                    enum_name(package, prize.get("itemType"), ITEM_TYPE_ENUM)?,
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

pub fn sync_permanent_balance(
    state: &mut PlayerState,
    data: &AutoChessData,
    now: i64,
) -> Result<(), RuleError> {
    if data
        .shared
        .get("permShopId")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Ok(());
    }
    let balance = active_season_shop(data, now)
        .and_then(|shop| shop.get("shopId").and_then(Value::as_str))
        .map_or(Ok(0), |shop_id| {
            stored_balance(state, &season_balance_path(shop_id))
        })?;
    let path = [ROOT, "shop", "permShop", "coin"];
    if state.get_i64(&path) != Some(balance) {
        state.set_value(&path, json!(balance))?;
    }
    Ok(())
}


/// An authored full template may settle the active terminal's ordinary
/// cosmetic milestones by real purchases from the current season. The only
/// authored starting asset is any shortfall after its normal mission merits;
/// it is not a retroactive battle payout and touches no weekly earnings.
/// Publish nothing if finite ordinary offers cannot reach the milestone.
pub(crate) fn settle_authored_terminal_themes(
    state: &mut PlayerState, package: &Package, data: &AutoChessData, now: i64,
) -> Result<usize, RuleError> {
    let Some(active) = active_season_shop(data, now) else { return Ok(0); };
    let id = required_string(active, "shopId")?;
    let (shop, owned_path) = resolve_shop(data, None::<&crate::TemplateShopTables>, id, now)?;
    let path: Vec<&str> = owned_path.iter().map(String::as_str).collect();
    if &shop != active || check_window(&shop, now).is_err() { return Ok(0); }
    let start = shop_entry(state.get(&path))?;
    let starting_spend = start["coinUsed"].as_i64().expect("checked shop record");
    let coin = start["coin"].as_i64().expect("checked shop record");
    let mut targets = Vec::new();
    let Some(prizes) = shop["accumulativePrizeGoods"].as_object() else { return Ok(0); };
    for prize in prizes.values() {
        if !matches!(enum_name(package, prize.get("itemType"), ITEM_TYPE_ENUM), Ok("AUTOCHESS_SKIN"))
            || prize["count"] != 1
        {
            continue;
        }
        let skin = required_string(prize, "itemId")?;
        if !data.shared["skinDataDict"].get(skin).is_some_and(Value::is_object)
            || state.contains(&[ROOT, "skins", skin])
        {
            continue;
        }
        let threshold = nonnegative_integer(prize, "costTotal")?;
        targets.push((skin.to_owned(), threshold));
    }
    let Some(target) = targets.iter().map(|(_, threshold)| *threshold).max() else { return Ok(0); };
    let groups = shop["shopGroup"].as_object()
        .ok_or_else(|| RuleError::internal("卫戍商店分组目录缺失"))?;
    let mut offers = Vec::new();
    for (group_id, group) in groups {
        for (good_id, good) in group["shopGood"].as_object().into_iter().flatten() {
            if !matches!(enum_name(package, good.get("goodType"), GOOD_TYPE), Ok("NORMAL"))
                || !matches!(enum_name(package, good["item"].get("type"), ITEM_TYPE_ENUM),
                    Ok("MATERIAL" | "CARD_EXP" | "GOLD"))
            {
                continue;
            }
            let Some(limit) = good["availCount"].as_i64().filter(|&limit| limit > 0) else { continue; };
            let price = configured_price(good)?;
            if price > 0 { offers.push((group_id, good_id, price, limit)); }
        }
    }
    let mut draft = state.fork();
    let authored_merit = target.saturating_sub(starting_spend).saturating_sub(coin).max(0);
    if authored_merit > 0 {
        let funded = coin.checked_add(authored_merit).filter(|balance| *balance <= MAX_COUNT)
            .ok_or_else(|| RuleError::internal("满配卫戍主题初始预算超限"))?;
        draft.set_i64(&season_balance_path(id), funded)?;
        sync_permanent_balance(&mut draft, data, now)?;
    }
    let notices = crate::system_push::RequestNotices::capture(&mut draft);
    for _ in 0..=offers.len().saturating_mul(2) {
        let entry = shop_entry(draft.get(&path))?;
        let gap = target.saturating_sub(entry["coinUsed"].as_i64().expect("checked shop record"));
        if gap <= 0 {
            execute(&mut draft, package, data, None::<&crate::TemplateShopTables>, now,
                "recvAccumulativePrize", &json!({"shopId":id}))?;
            let unlocked = targets.iter().filter(|(skin, _)| {
                draft.get_i64(&[ROOT, "skins", skin, "unlockTs"]).is_some_and(|time| time <= now)
            }).count();
            if unlocked > 0 {
                // A synthesized starting collection does not generate a new
                // notification for the player who will receive this template.
                notices.take(&mut draft)?;
                *state = draft;
            }
            return Ok(unlocked);
        }
        let wallet = entry["coin"].as_i64().expect("checked shop record");
        let mut choices = Vec::new();
        for &(group, good, price, limit) in &offers {
            let remaining = limit.saturating_sub(bought_count(&entry, good));
            if remaining <= 0 || price > wallet { continue; }
            match check_group(package, &entry, &shop, group, now) {
                Ok(()) => choices.push((good, price, remaining)),
                Err(RuleError::BadRequest(_)) => {},
                Err(error) => return Err(error),
            }
        }
        let Some((good, price, remaining)) = choices.into_iter().min_by_key(|&(id, price, _)| {
            (price > gap, if price > gap {price} else {-price}, id)
        }) else { return Ok(0); };
        let count = (gap / price).max(1).min(remaining).min(wallet / price);
        execute(&mut draft, package, data, None::<&crate::TemplateShopTables>, now, "buyGood",
            &json!({"shopId":id,"goodId":good,"count":count}))?;
    }
    Ok(0)
}

fn active_season_shop(data: &AutoChessData, now: i64) -> Option<&Value> {
    let (activity_id, version_id) = data.active_version(now)?;
    data.season(activity_id, version_id)?.get("seasonShop")
}

fn season_balance_path(shop_id: &str) -> [&str; 5] {
    [ROOT, "shop", "seasonShop", shop_id, "coin"]
}

fn stored_balance(state: &mut PlayerState, path: &[&str]) -> Result<i64, RuleError> {
    let Some(value) = state.get(path) else {
        return Ok(0);
    };
    value
        .as_i64()
        .filter(|balance| (0..=MAX_COUNT).contains(balance))
        .ok_or_else(|| RuleError::internal("卫戍商店认证余额无效"))
}

fn owns_cosmetic(state: &mut PlayerState, reward: &RewardBundle) -> bool {
    let id = reward.id.as_str();
    match reward.item_type.as_str() {
        "CHAR_SKIN" => state.get_i64(&["skin", "characterSkins", id]).unwrap_or(0) > 0,
        "PLAYER_AVATAR" => state.contains(&["avatar", "avatar_icon", id]),
        "EMOTICON_SET" => state
            .get(&["emoticon", "unlockTheme"])
            .and_then(|themes| {
                themes
                    .as_array()
                    .map(|themes| themes.iter().any(|theme| theme == id))
            })
            .unwrap_or(false),
        _ => false,
    }
}

fn resolve_shop(
    data: &AutoChessData,
    tables: Option<&impl ShopPreview>,
    shop_id: &str,
    now: i64,
) -> Result<(Value, Vec<String>), RuleError> {
    if data.shared.get("permShopId").and_then(Value::as_str) == Some(shop_id) {
        let shop =
            if let Some(shop) = tables.and_then(|tables| tables.preview_goods(shop_id, now)) {
                shop
            } else if shop_id == PERMANENT_ID {
                // r451499 货单复原。官服分组及商品键待采集，发布目录可覆盖本地目录。
                static CATALOG: OnceLock<Value> = OnceLock::new();
                let mut shop = CATALOG
                    .get_or_init(|| {
                        dtnext_json::from_str(include_str!(
                            "../../../../../data/autochess/permanent-shop.json"
                        ))
                        .expect("内置卫戍常规商店目录")
                    })
                    .clone();
                if let Some(price) =
                    active_season_shop(data, now).and_then(|season| season.get("price"))
                {
                    shop["price"] = price.clone();
                }
                shop
            } else {
                return Err(RuleError::internal(format!(
                    "正式模板商店目录缺少卫戍常规商店 {shop_id}"
                )));
            };
        return Ok((shop, PERMANENT_STATE.map(str::to_owned).to_vec()));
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
                crate::system_push::enqueue(state, "unlockAutoChessSkin",
                    json!({"skinId":reward.id}))?;
            }
            items.push(json!({"id": reward.id, "type": reward.item_type, "count": 1}));
        } else if reward.item_type == "EMOTICON_SET" {
            let configured_type = package
                .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
                .and_then(|item| item.i64("ItemType"))
                .and_then(|kind| package.enum_name(ITEM_TYPE_ENUM, kind));
            if reward.count != 1 || configured_type != Some("EMOTICON_SET") {
                return Err(RuleError::internal("卫戍商店表情套组配置无效"));
            }
            if !state.grant_reward(package, now, reward)? {
                return Err(RuleError::bad_request("已拥有该商品"));
            }
            items.push(json!({"id": reward.id, "type": reward.item_type, "count": 1}));
        } else {
            items.extend(state.grant_template_reward(package, now, reward)?);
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
        enum_name(package, item.get("type"), ITEM_TYPE_ENUM)?,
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


#[cfg(test)]
mod authored_terminal_theme_tests {
    use super::*;


    #[test]
    #[ignore = "requires the real CN 2.8.01 e79 package"]
    fn e79_authored_five_hundred_shortfall_is_not_a_recorded_battle_reward() {
        let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap()).unwrap();
        let now = 1_797_664_200;
        let data = AutoChessData::load(&package).unwrap();
        let mut seed = PlayerState::default_minimal();
        let mut normal_grant = 0;
        let (activity, version) = data.active_version(now).unwrap();
        let season = data.season(activity, version).unwrap();
        for row in season["periodicalRewards"].as_object().unwrap().values() {
            normal_grant += row["rewards"][0]["count"].as_i64().unwrap();
        }
        assert_eq!(normal_grant, 2500);
        let id = required_string(&season["seasonShop"], "shopId").unwrap();
        seed.set_i64(&season_balance_path(id), normal_grant).unwrap();
        assert_eq!(settle_authored_terminal_themes(&mut seed, &package, &data, now).unwrap(), 1);
        let shop = seed.get(&[ROOT, "shop", "seasonShop", id]).unwrap();
        assert_eq!(shop["coin"], 0);
        assert_eq!(shop["coinUsed"], 3000);
        let spend: i64 = shop["info"].as_array().unwrap().iter().map(|row| {
            let (_, _, good) = find_good(&season["seasonShop"], row["id"].as_str().unwrap()).unwrap();
            configured_price(good).unwrap() * row["count"].as_i64().unwrap()
        }).sum();
        assert_eq!(spend - normal_grant, 500);
        assert!(shop["mainRewardRecv"].as_array().unwrap().iter().any(|v| v=="act3autochess_prize_1"));
        assert!(!seed.contains(&[ROOT, "seasons", activity, "battle"]));
        assert!(!seed.contains(&[ROOT, "skins", "ac_s_closur"]));
        let original = seed.storage_bytes();
        assert_eq!(settle_authored_terminal_themes(&mut seed, &package, &data, now).unwrap(), 0);
        assert_eq!(seed.storage_bytes(), original);
        eprintln!("2500 native initial merits + 500 authored starting merits; 3000 spent in recorded ordinary purchases; one theme claimed");
    }

    #[test]
    #[ignore = "requires the real CN 2.8.01 e79 package"]
    fn e79_full_template_earns_the_regular_terminal_theme_once() {
        let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap()).unwrap();
        let now = 1_797_664_200;
        let data = AutoChessData::load(&package).unwrap();
        let (activity, version) = data.active_version(now).unwrap();
        let season = data.season(activity, version).unwrap();
        let active = &season["seasonShop"];
        assert_eq!(active["shopId"], "shop_act3autochess");
        let mut full = crate::save_template(crate::SaveTemplate::Maxed, Some(&package), now).unwrap();
        let shop_state = full.get(&[ROOT,"shop","seasonShop","shop_act3autochess"]).unwrap();
        let price_sum: i64 = shop_state["info"].as_array().unwrap().iter().map(|row| {
            let (_, _, good) = find_good(active, row["id"].as_str().unwrap()).unwrap();
            configured_price(good).unwrap() * row["count"].as_i64().unwrap()
        }).sum();
        assert_eq!(price_sum, 3000);
        assert_eq!(shop_state["coinUsed"].as_i64(), Some(price_sum));
        assert_eq!(shop_state["coin"], 0);
        assert_eq!(shop_state["mainRewardRecv"].as_array().unwrap().iter()
            .filter(|item| *item == "act3autochess_prize_1").count(), 1);
        assert_eq!(full.get_i64(&[ROOT,"skins","ac_s_closur","unlockTs"]), Some(now));
        assert!(full.contains(&[ROOT,"skins","ac_n_initial"]));
        assert_eq!(full.get_i64(&[ROOT,"skins","ac_n_iron","unlockTs"]), Some(now));
        assert_eq!(full.get_str(&[ROOT,"skinSelect"]).as_deref(), Some("ac_n_initial"));
        let bands = full.get(&[ROOT, "band"]).unwrap();
        let configured = season["bandDataListDict"].as_object().unwrap();
        assert_eq!(configured.len(), 61);
        assert!(configured.keys().all(|id| bands[id] == 1));
        let before = full.storage_bytes();
        assert_eq!(settle_authored_terminal_themes(&mut full,&package,&data,now).unwrap(), 0);
        assert_eq!(full.storage_bytes(), before);
        super::super::appearance::execute(&mut full,&package,&data,now, "chooseSkin",
            &json!({"skinId":"ac_n_iron"})).unwrap();
        assert_eq!(full.get_str(&[ROOT,"skinSelect"]).as_deref(), Some("ac_n_iron"));
        let mut beginner = crate::save_template(crate::SaveTemplate::NewPlayer, Some(&package), now).unwrap();
        assert!(!beginner.contains(&[ROOT,"skins","ac_n_iron"]));
        assert!(!beginner.contains(&[ROOT,"skins","ac_s_closur"]));
        eprintln!("native spend {price_sum}; regular theme received once; visual test theme authored; all 61 strategies individually present");
    }
}
