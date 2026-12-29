//! Store list sources. Native contract schedules and explicit local stock stay distinct.

use super::*;

pub(super) fn supplement_local_level_gp(src: &ConfigBlobs, gp: &mut Value) -> RuleResult {
    const FILE: &str = "local-level-gp.json";
    let bytes = some_or!(src.get(FILE), return Ok(()));
    let offers = some_or!(
        gp.get_mut("levelGP").and_then(Value::as_array_mut),
        return Ok(())
    );
    let extra: Value = dtnext_json::from_slice(bytes)
        .map_err(|err| RuleError::internal(format!("本机等级礼包配置无效：{err}")))?;
    let anchor = some_or!(extra["anchorGoodId"].as_str(), return Ok(()));
    if !offers.iter().any(|row| {
        row["goodId"] == anchor && crate::shop_buy::diamond_level_gp_price(row, "level").is_some()
    }) {
        return Ok(());
    }
    for row in extra["levelGP"].array_items() {
        let id = row["goodId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .or_internal("本机等级礼包缺商品 ID")?;
        if offers.iter().any(|existing| existing["goodId"] == id) {
            continue;
        }
        if crate::shop_buy::diamond_level_gp_price(row, "level").is_none()
            || row["items"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(RuleError::internal("本机等级礼包缺游戏内价格或物品"));
        }
        let mut row = row.clone();
        row["displayName"] = json!(format!(
            "【本机】{}",
            row["displayName"].as_str().unwrap_or(id)
        ));
        offers.push(row);
    }
    Ok(())
}

pub(super) fn describe_rename_expiry(package: &Package, pack: &mut Value) {
    let (Some(good), Some(items)) = (pack["goodId"].as_str(), pack["items"].as_array()) else {
        return;
    };
    let updates: Vec<_> = items
        .iter()
        .filter(|row| row["type"] == "RENAMING_CARD" && row["count"] == 1)
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let days = crate::economy::shop_items::rename_valid_days(package, good, id).ok()??;
            Some((id.to_owned(), days))
        })
        .collect();
    for (id, days) in updates {
        if let Some(info) = pack["specialItemInfos"][id].as_object_mut() {
            let desc = info.field_str("specialDesc").unwrap_or_default();
            info.insert(
                "specialDesc".to_owned(),
                json!(format!("{desc}领取后 {days} 天到期。")),
            );
        }
    }
}

/// The two native level ladders are independent. Other payment shapes are
/// not interpreted as a level progression.
pub(super) fn level_gp_series(pack: &Value) -> Option<bool> {
    if crate::shop_buy::is_free_gp(pack) {
        Some(true)
    } else if crate::shop_buy::diamond_level_gp_price(pack, "level").is_some() {
        Some(false)
    } else {
        None
    }
}

// 内容包缺失时允许使用静态目录，加载后须核对 GP 商品 ID。
pub(super) fn gp_good_known(package: Option<&Package>, good_id: &str) -> bool {
    let package = some_or!(package, return true);
    if good_id.is_empty() {
        return false;
    }
    if package
        .record(SHOP_TABLE, SHOP_GP_CONTAINER, good_id)
        .is_some()
    {
        return true;
    }
    monthly_sub_good_id(Some(package)).is_some_and(|known| known == good_id)
}

pub mod credit_shop {
    //! 信用商店的分组和解锁顺序来自当前包；客户端不分发每日随机货架或合同价格。
    use crate::calendar::{civil_from_days, days_from_civil};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::SHOP_CLIENT_TABLE;

    const CREDIT_UNLOCK_FIELD: &str = "CreditUnlockGroup";
    pub const RESET_OFFSET_SECS: i64 = 4 * 3600;
    const OPENING_SPENT: &[&str] = &["shop", "socialDayOpeningSpent"];
    const DAY_KEY: [&str; 2] = ["shop", "socialDay"];
    const FIRST_OVERFLOW: &[&str] = &["shop", "creditOverflowKept"];
    const CARRYOVER_DAY: &[&str] = &["shop", "creditCarryoverDay"];

    /// 同一内容包声明的跨日余额上限，不限制当天的信用获取。
    pub fn diagnostic_credit_limit(package: &Package) -> Option<i64> {
        use dtnext_rules_core::character::GAME_DATA_TABLE;

        package
            .root(GAME_DATA_TABLE)?
            .i64("CreditLimit")
            .filter(|limit| *limit > 0)
    }

    /// 有可靠日期的存档按已跨越的游戏日结算，货架可能早于上次登录。
    pub fn settle_daily_carryover(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<bool> {
        let Some(limit) = diagnostic_credit_limit(package) else {
            return Ok(false);
        };
        let previous = crate::ext::ext_get_i64(state, CARRYOVER_DAY)
            .or_else(|| crate::reset::imported_day(state));
        let day = day_index(if previous.is_none() { shelf_time(state, now) } else { now });
        if previous.is_some_and(|known| known >= day) {
            return Ok(false);
        }
        state.try_update(|candidate| {
            if let Some(previous) = previous {
                let currency = dtnext_state::WalletCurrency::SocialPoint;
                let balance = candidate.wallet_balance(currency);
                if balance > limit {
                    let first = crate::ext::ext_get_i64(candidate, FIRST_OVERFLOW).unwrap_or(0) == 0;
                    if first {
                        crate::ext::ext_set_i64(candidate, FIRST_OVERFLOW, 1)?;
                    }
                    // 首次超额只豁免一个结算日，离线期间的第二个凌晨仍须清零超额部分。
                    if !first || day.saturating_sub(previous) > 1 {
                        candidate.wallet_set(currency, limit)?;
                    }
                }
            }
            crate::ext::ext_set_i64(candidate, CARRYOVER_DAY, day)
        })
    }

    pub use crate::reset::game_day_key as day_index;

    pub fn social_prefix(now: i64) -> String {
        let (year, month, day) = civil_from_days(day_index(now));
        format!("SOCIAL{year}{month:02}{day:02}")
    }

    fn stored_shelf_day(state: &mut PlayerState) -> Option<i64> {
        let shop = state.get_str(&["shop", "SOCIAL", "curShopId"])?;
        let date = shop.strip_prefix("SOCIAL")?;
        if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let date = date.parse::<i64>().ok()?;
        let (year, month, day) = (date / 10000, date / 100 % 100, date % 100);
        let key = days_from_civil(year, month, day);
        (civil_from_days(key) == (year, month, day)).then_some(key)
    }

    // 货架抽样、合同分组和限购记录共用同一天，回拨时沿用最近一次开店的货架。
    fn shelf_time(state: &mut PlayerState, now: i64) -> i64 {
        crate::ext::ext_get_i64(state, &DAY_KEY)
            .or_else(|| stored_shelf_day(state).max(crate::reset::imported_day(state)))
            .map_or(now, |day| now.max(crate::reset::game_day_start_from_key(day)))
    }

    pub fn refresh_daily(state: &mut PlayerState, now: i64) -> RuleResult<bool> {
        let now = shelf_time(state, now);
        let day = day_index(now);
        if crate::ext::ext_get_i64(state, &DAY_KEY) == Some(day)
            && crate::ext::ext_get_i64(state, OPENING_SPENT).is_some()
        {
            return Ok(false);
        }
        let today = social_prefix(now);
        let saved_shop = state.get_str(&["shop", "SOCIAL", "curShopId"]);
        let spent = state.get_i64_or_zero(&["shop", "SOCIAL", "costSocialPoint"]);
        // 只有旧档已在本日购买、且没有开店快照时无法还原原门槛；次日恢复正常。
        let imported_purchases = saved_shop.as_deref() == Some(today.as_str())
            && state.get(&["shop", "SOCIAL", "info"]).is_some_and(|info| {
                info.array_items()
                    .any(|row| row["count"].as_i64().is_some_and(|n| n > 0))
            });
        crate::ext::ext_set_i64(
            state,
            OPENING_SPENT,
            if imported_purchases { -1 } else { spent },
        )?;
        if saved_shop.as_deref() == Some(today.as_str()) {
            crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
            return Ok(true);
        }
        state.set_value(&["shop", "SOCIAL", "info"], json!([]))?;
        state.set_value(&["shop", "SOCIAL", "curShopId"], json!(today))?;
        crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
        Ok(true)
    }

    struct ContractTier {
        group: String,
        char_id: String,
        unlock: i64,
    }

    fn contract_tiers(package: &Package, now: i64) -> Option<Vec<ContractTier>> {
        let mut rows = Vec::new();
        for (group, record) in package.record_entries(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD)? {
            let record = record?;
            let started = record.i64("StartDateTime")?;
            if started > now {
                continue;
            }
            let entries = record.list("CharDict")?;
            for i in 0..entries.len() {
                let entry = entries.table(i)?;
                rows.push((
                    started,
                    entry.i64("SortId")?,
                    ContractTier {
                        group: group.to_owned(),
                        char_id: entry.nonempty_str("CharId")?.to_string(),
                        unlock: entry.i64("UnlockNum")?,
                    },
                ));
            }
        }
        rows.sort_by(|a, b| (a.0, &a.2.group, a.1).cmp(&(b.0, &b.2.group, b.1)));
        Some(rows.into_iter().map(|(_, _, tier)| tier).collect())
    }

    fn char_purchase(state: &mut PlayerState) -> Map<String, Value> {
        state
            .get(&["shop", "SOCIAL", "charPurchase"])
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default()
    }

    fn count_owned(purchases: &Map<String, Value>, char_id: &str) -> i64 {
        purchases
            .get(char_id)
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)
    }

    /// 将今日购买还原为开店时的已购数量；本日已售合同仍在原位。
    fn contract_progress<'a>(
        tiers: &'a [ContractTier],
        purchased: &Map<String, Value>,
    ) -> Option<&'a ContractTier> {
        use std::collections::BTreeMap;

        let mut owned_by_char: BTreeMap<&str, i64> = BTreeMap::new();
        let mut next = None;
        for tier in tiers {
            let remaining = owned_by_char
                .entry(&tier.char_id)
                .or_insert_with(|| count_owned(purchased, &tier.char_id));
            if *remaining > 0 {
                *remaining -= 1;
            } else {
                next = next.or(Some(tier));
            }
        }
        next
    }

    pub(in crate::economy::shop) fn social_good_list(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        credit: &super::super::availability::CreditShelf,
    ) -> Result<Value, &'static str> {
        let package = package.ok_or("信用交易所缺少对应原包。")?;
        let now = shelf_time(state, now);
        let prefix = social_prefix(now);
        let purchases = char_purchase(state);
        let mut opening = purchases.clone();
        let contract_prefix = format!("{prefix}_T1_");
        if let Some(info) = state.get(&["shop", "SOCIAL", "info"]) {
            for row in info.array_items() {
                if let Some(id) = row["id"]
                    .as_str()
                    .and_then(|id| id.strip_prefix(&contract_prefix))
                {
                    let before = count_owned(&opening, id)
                        .saturating_sub(row["count"].as_i64().unwrap_or(0).max(0))
                        .max(0);
                    opening.insert(id.to_string(), json!(before));
                }
            }
        }
        let tiers = contract_tiers(package, now).ok_or("信用合同分组或解锁条件无效。")?;
        let next = contract_progress(&tiers, &opening);
        let group = next
            .or_else(|| tiers.last())
            .ok_or("原包没有当前已生效的信用合同分组。")?;
        let spent = state.get_i64_or_zero(&["shop", "SOCIAL", "costSocialPoint"]);
        let balance_at_open = crate::ext::ext_get_i64(state, OPENING_SPENT).unwrap_or(spent);
        let mut goods = Vec::new();
        if let Some(tier) = next {
            let bought_today =
                count_owned(&purchases, &tier.char_id) > count_owned(&opening, &tier.char_id);
            if bought_today || tier.unlock <= balance_at_open {
                let price = credit
                    .prices
                    .get(&tier.unlock)
                    .ok_or("缺少该信用合同门槛的报价。")?;
                let name = package
                    .character(&tier.char_id)
                    .and_then(|row| row.nonempty_str("Name"))
                    .ok_or("信用合同的干员不在当前原包。")?;
                goods.push(json!({"goodId":format!("{prefix}_T1_{}",tier.char_id),
                    "displayName":name, "originPrice":price,"price":price,"discount":0.0,
                    "slotId":1,"availCount":1,"item":{"id":tier.char_id,"count":1,"type":"CHAR"}}));
            }
        }
        let offset = goods.len();
        // 官方权重未公布，按账号和业务日固定本地抽样结果。
        use dtnext_rules_core::random::{fnv1a_from, index, next_u64, shuffle_by};
        let uid = state.uid().unwrap_or_default();
        let mut seed = fnv1a_from(day_index(now) as u64, &[uid.as_bytes()]);
        let mut positions: Vec<_> = (0..credit.items.len()).collect();
        shuffle_by(&mut positions, |n| index(&mut seed, n));
        let discount_slots = 3 + index(&mut seed, 5);
        let mut selected = Vec::new();
        for (i, j) in positions
            .into_iter()
            .take(credit.slots - offset)
            .enumerate()
        {
            let mut row = credit.items[j].clone();
            let mut off = 0i64;
            if i < discount_slots {
                let roll = next_u64(&mut seed);
                off = if roll % 32 == 0 && row["allow99"] == true {
                    99
                } else if roll % 32 == 0 && row["allow95"] == true {
                    95
                } else if roll & 1 == 1 {
                    75
                } else {
                    50
                };
            }
            if let Some(fields) = row.as_object_mut() {
                fields.remove("allow95");
                fields.remove("allow99");
            }
            row["discount"] = json!(off as f64 / 100.0);
            let price = row["originPrice"].as_i64().ok_or("信用商品原价无效。")?;
            row["price"] = json!(price * (100 - off) / 100);
            selected.push((off, row));
        }
        selected.sort_by_key(|(off, _)| std::cmp::Reverse(*off));
        for (i, (_, mut row)) in selected.into_iter().enumerate() {
            let n = i + 1;
            row["goodId"] = json!(format!("{prefix}_T2_goods_{n}_{n}"));
            row["slotId"] = json!(offset + n);
            goods.push(row);
        }
        Ok(
            json!({"goodList":goods,"charPurchase":purchases,"costSocialPoint":spent,
            "creditGroup":group.group,"curShopId":prefix}),
        )
    }
}

pub mod limited_shop {
    // 寻访 UP 和历史干员不能证明兑换资格，只有当期正式目录才能授权兑换。

    use crate::gacha::GachaTables;
    use crate::shop::{ShopListKind, ShopTables};
    use dtnext_rules_core::character::GAME_DATA_TABLE;
    use dtnext_rules_core::item::{consumable, item_type_name};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::SHOP_CLIENT_TABLE;
    use std::collections::{BTreeMap, HashSet};

    const MODEL: &str = "EPGS_COIN";

    struct ContractTerms {
        rate: i64,
        end_by_coin: BTreeMap<String, i64>,
    }

    fn contract_terms(package: &Package) -> Option<ContractTerms> {
        let rate = package
            .root(GAME_DATA_TABLE)?
            .i64("LmtgstoEpgsratio")
            .filter(|&n| (1..=i64::from(i32::MAX)).contains(&n))?;
        if item_type_name(package, MODEL).as_deref() != Some("EPGS_COIN") {
            return None;
        }
        let shop = package.root(SHOP_CLIENT_TABLE)?;
        let mut windows = BTreeMap::new();
        for row in shop.records("LimitedShopSchedule") {
            let (Some(pool), Some(coin), Some(start), Some(end)) = (
                row.nonempty_str("GachaPoolId"),
                row.nonempty_str("LMTGSId"),
                row.i64("StartTime"),
                row.i64("EndTime"),
            ) else {
                continue;
            };
            if start <= 0
                || end < start
                || item_type_name(package, coin).as_deref() != Some("LMTGS_COIN")
            {
                continue;
            }
            let window = Some((pool, start, end));
            windows
                .entry(coin)
                .and_modify(|old| {
                    if *old != window {
                        *old = None;
                    }
                })
                .or_insert(window);
        }
        let end_by_coin = windows
            .into_iter()
            .filter_map(|(coin, window)| Some((coin.to_owned(), window?.2)))
            .collect();
        Some(ContractTerms { rate, end_by_coin })
    }

    /// The published shop expiry (not the draw expiry) and a saved instance must agree.
    pub fn settle_expired_contracts(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<i64> {
        let terms = package.cached_projection(|| contract_terms(package));
        let Some(terms) = terms.as_ref() else {
            return Ok(0);
        };
        let mut debits = Vec::new();
        let mut total = 0_i64;
        for (coin, &end) in &terms.end_by_coin {
            if consumable::active(end, now) {
                continue;
            }
            for key in state.object_keys(&["consumable", coin]).unwrap_or_default() {
                if !key.parse::<i32>().is_ok_and(|id| id > 0)
                    || state.get_i64(&["consumable", coin, &key, "ts"]) != Some(end)
                {
                    continue;
                }
                let Some(count) = state
                    .get_i64(&["consumable", coin, &key, "count"])
                    .filter(|&n| (1..=i64::from(i32::MAX)).contains(&n))
                else {
                    continue;
                };
                total = total
                    .checked_add(count)
                    .or_internal("寻访数据契约数量溢出")?;
                debits.push((coin, key));
            }
        }
        if total == 0 {
            return Ok(0);
        }
        let gain = total
            .checked_mul(terms.rate)
            .or_internal("寻访参数模型数量溢出")?;
        let balance = state
            .inventory_count(MODEL)
            .checked_add(gain)
            .filter(|&count| (0..=i64::from(i32::MAX)).contains(&count))
            .or_internal("寻访参数模型余额超出范围")?;
        state.try_update(|candidate| {
            for (coin, key) in debits {
                candidate.set_i64(&["consumable", coin, &key, "count"], 0)?;
            }
            candidate.inventory_set(MODEL, balance)?;
            Ok(gain)
        })
    }

    fn exact_int(value: Option<&Value>) -> Option<i64> {
        let value = value?;
        value.as_i64().or_else(|| {
            let n = value.as_f64()?;
            (n.is_finite() && n.fract() == 0.0 && n >= i64::MIN as f64 && n < -(i64::MIN as f64))
                .then_some(n as i64)
        })
    }

    /// 时间字段沿用 good_window_open 的别名；缺失或相互冲突的数据不能当成永久有效。
    fn explicit_time(row: &Value, aliases: &[&str]) -> Option<i64> {
        let mut values = aliases.iter().filter_map(|key| row.get(*key));
        let time = exact_int(values.next())?;
        if time <= 0 || values.any(|value| exact_int(Some(value)) != Some(time)) {
            return None;
        }
        Some(time)
    }

    fn positive_count(value: Option<&Value>) -> bool {
        exact_int(value).is_some_and(|value| (1..=i64::from(i32::MAX)).contains(&value))
    }

    fn row_matches(row: &Value, good_id: &str, pool_id: &str, coin_id: &str, now: i64) -> bool {
        if !good_id
            .strip_prefix(pool_id)
            .and_then(|part| part.strip_prefix('_'))
            .is_some_and(|suffix| !suffix.is_empty())
        {
            return false;
        }
        let (Some(price), Some(item)) = (row.get("price"), row.get("item")) else {
            return false;
        };
        let (Some(start), Some(end)) = (
            explicit_time(row, crate::shop::GOOD_START),
            explicit_time(row, crate::shop::GOOD_END),
        ) else {
            return false;
        };
        start <= now
            && now <= end
            && price.field_str("id") == Some(coin_id)
            && price.field_str("type") == Some("LMTGS_COIN")
            && positive_count(price.get("count"))
            && item.field_str("id").is_some_and(|id| !id.trim().is_empty())
            && item.field_str("type") == Some("CHAR")
            && positive_count(item.get("count"))
            && exact_int(row.get("availCount"))
                .is_some_and(|limit| (-1..=i64::from(i32::MAX)).contains(&limit))
    }

    fn explicit_rows(static_list: &Value, pool_id: &str, coin_id: &str, now: i64) -> Vec<Value> {
        let rows = some_or!(static_list.field_array("goodList"), return Vec::new());
        let mut seen = HashSet::new();
        rows.iter()
            .filter(|row| {
                let id = some_or!(row.field_str("goodId"), return false);
                row_matches(row, id, pool_id, coin_id, now) && seen.insert(id.to_owned())
            })
            .cloned()
            .collect()
    }

    pub fn list_body(shop: &ShopTables, tables: Option<&GachaTables>, now: i64) -> Value {
        let goods = tables.and_then(|tables| {
            let pool = tables.current_limited_pool(now)?;
            let end = tables.limited_shop_end(pool)?;
            if pool.lmtgsid.is_empty() || now < pool.open_time || !consumable::active(end, now) {
                return None;
            }
            let captured = explicit_rows(
                shop.table(ShopListKind::Lmtgs), &pool.pool_id, &pool.lmtgsid, now,
            );
            if !shop.original || !captured.is_empty() {
                return Some(captured);
            }
            let terms = tables.limited_contract_members(pool)?;
            let goods = terms.into_iter().enumerate().map(|(i, (id, rarity))| {
                let cheaper = shop.exchange_facts["contractReductions"]
                    .get(&id)
                    .and_then(Value::as_str)
                    .and_then(|threshold| tables.pool(threshold))
                    .is_some_and(|p| pool.open_time >= p.open_time);
                let price = if rarity == 4 { 75 } else if cheaper { 200 } else { 300 };
                let slot = i + 1;
                json!({
                    "goodId": format!("{}_{slot}", pool.pool_id),
                    "goodType": "NORMAL", "startTime": pool.open_time, "endTime": end,
                    "availCount": -1, "sortId": slot,
                    "item": {"id": id, "count": 1, "type": "CHAR"},
                    "price": {"id": pool.lmtgsid, "count": price, "type": "LMTGS_COIN"},
                })
            }).collect();
            Some(goods)
        }).unwrap_or_default();
        json!({ "goodList": goods, "newFlag": [] })
    }
}

pub(super) mod low_local {
    use crate::calendar::{civil_from_days, days_from_civil};
    use dtnext_rules_core::prelude::*;

    pub(in super::super) const FILE: &str = "local-low-shelf.json";

    // Civil days in the store cross their in-game boundary at 04:00 China time.
    const MONTH_OFFSET: i64 = 4 * 3600;
    const DAY: i64 = 86_400;

    pub(in super::super) fn catalog(config: &Value, now: i64) -> Option<Value> {
        let tiers = config.get("tiers")?.as_array()?;
        let items = config.get("items")?.as_array()?;
        if tiers.is_empty() || items.is_empty() {
            return None;
        }
        let (year, month, _) = civil_from_days(now.checked_add(MONTH_OFFSET)?.div_euclid(DAY));
        let (next_year, next_month) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        let end = days_from_civil(next_year, next_month, 1)
            .checked_mul(DAY)?
            .checked_sub(MONTH_OFFSET + 1)?;
        let period = format!("dtnextLocalLS_{year}_{month:02}");
        let groups: Vec<_> = (1..=tiers.len())
            .map(|n| format!("{period}_Group_{n}"))
            .collect();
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
            let name = row
                .get("displayName")?
                .as_str()
                .filter(|name| !name.is_empty())?;
            row.insert("displayName".into(), json!(format!("【本机】{name}")));
            row.insert("goodId".into(), json!(id));
            row.insert("groupId".into(), json!(group));
            goods.push(Value::Object(row));
        }
        Some(
            json!({"type":1, "shopEndTime":end, "groups":groups, "groupsInfo":group_info,
                    "newFlag":[], "goodList":goods}),
        )
    }
}
