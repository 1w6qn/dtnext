use super::*;

pub(super) struct Ledger(Map<String, Value>);

impl Ledger {
    pub(super) fn load(state: &mut PlayerState, catalog: &Catalog<'_>) -> RuleResult<Self> {
        let value = state.get(catalog.path());
        let mut entry = match value {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(entry)) => entry,
            _ => return Err(RuleError::internal("卫戍商店存档必须是对象")),
        };
        entry.entry("coin").or_insert(json!(0));
        if entry.get("coinUsed").is_none_or(Value::is_null) {
            entry.insert("coinUsed".to_owned(), json!(0));
        }
        for name in ["coin", "coinUsed"] {
            RuleError::internal_if(
                !entry
                    .get(name)
                    .and_then(Value::as_i64)
                    .is_some_and(|value| (0..=MAX_COUNT).contains(&value)),
                "卫戍商店余额或累计消费无效",
            )?;
        }
        for (name, default) in [
            ("info", json!([])),
            ("progressInfo", json!({})),
            ("mainRewardRecv", json!([])),
        ] {
            if entry.get(name).is_none_or(Value::is_null) {
                entry.insert(name.to_owned(), default);
            }
        }
        let info = entry["info"]
            .as_array()
            .or_internal("卫戍商店购买记录无效")?;
        let mut ids = BTreeSet::new();
        for record in info {
            let id = required_string(record, "id")?;
            RuleError::internal_if(
                !ids.insert(id)
                    || !record
                        .field_i64("count")
                        .is_some_and(|value| (0..=MAX_COUNT).contains(&value)),
                "卫戍商店购买次数无效或重复",
            )?;
        }
        entry["progressInfo"]
            .as_object()
            .or_internal("卫戍商店阶梯记录无效")?;
        let received = entry["mainRewardRecv"]
            .as_array()
            .or_internal("卫戍商店累计领奖记录无效")?;
        RuleError::internal_if(
            received
                .iter()
                .any(|value| value.as_str().is_none_or(str::is_empty)),
            "卫戍商店累计领奖编号无效",
        )?;

        Ok(Self(entry))
    }

    pub(super) fn save(self, state: &mut PlayerState, catalog: &Catalog<'_>) -> RuleResult {
        state.set_value(catalog.path(), Value::Object(self.0))?;
        Ok(())
    }

    pub(super) fn balance(&self) -> i64 {
        self.0["coin"].as_i64().expect("validated shop coin")
    }

    pub(super) fn spent(&self) -> i64 {
        self.0["coinUsed"]
            .as_i64()
            .expect("validated shop coin used")
    }

    pub(super) fn set_balance(&mut self, coin: i64) {
        self.0["coin"] = json!(coin);
    }

    pub(super) fn cost_after_purchase(&self, coin: i64, price: i64) -> RuleResult<i64> {
        RuleError::reject_if(coin < price, "卫戍商店认证不足")?;

        self.spent()
            .checked_add(price)
            .filter(|used| *used <= MAX_COUNT)
            .or_bad_request("卫戍商店累计消费溢出")
    }

    pub(super) fn record_spend(&mut self, coin: i64, coin_used: i64) {
        self.0.insert("coin".to_owned(), json!(coin));
        self.0.insert("coinUsed".to_owned(), json!(coin_used));
    }

    pub(super) fn bought_count(&self, good_id: &str) -> i64 {
        self.0["info"]
            .as_array()
            .expect("validated shop info")
            .iter()
            .find(|record| record.field_str("id") == Some(good_id))
            .and_then(|record| record.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    pub(super) fn record_count(&mut self, good_id: &str, total: i64) {
        let records = self
            .0
            .get_mut("info")
            .and_then(Value::as_array_mut)
            .expect("validated shop info");
        if let Some(record) = records
            .iter_mut()
            .find(|record| record.field_str("id") == Some(good_id))
        {
            record["count"] = json!(total);
        } else {
            records.push(json!({"id": good_id, "count": total}));
        }
    }

    pub(super) fn progress_state(&self, id: &str) -> RuleResult<(i64, i64)> {
        let record = some_or!(self.0["progressInfo"].get(id), return Ok((1, 0)));
        let order = positive_integer(record, "order")?;
        let consumed = record
            .field_i64("count")
            .filter(|count| (0..=1).contains(count))
            .or_internal("卫戍商店阶梯购买状态无效")?;
        Ok((order, consumed))
    }

    pub(super) fn advance_tier(&mut self, progress_id: &str, order: i64, next_order: Option<i64>) {
        self.0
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
    }

    pub(super) fn received(&self) -> &[Value] {
        self.0["mainRewardRecv"]
            .as_array()
            .expect("validated shop rewards")
    }

    pub(super) fn record_claims<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        self.0
            .get_mut("mainRewardRecv")
            .and_then(Value::as_array_mut)
            .expect("validated shop rewards")
            .extend(ids.map(|id| json!(id)));
    }
}

pub fn sync_permanent_balance(
    state: &mut PlayerState,
    data: &AutoChessData,
    now: i64,
) -> RuleResult {
    if data
        .shared
        .field_str("permShopId")
        .is_none_or(str::is_empty)
    {
        return Ok(());
    }
    let balance = active_season_shop(data, now)
        .and_then(|shop| shop.field_str("shopId"))
        .map_or(Ok(0), |shop_id| {
            stored_balance(state, &season_balance_path(shop_id))
        })?;
    let path = [ROOT, "shop", "permShop", "coin"];
    if state.get_i64(&path) != Some(balance) {
        state.set_value(&path, json!(balance))?;
    }
    Ok(())
}

pub(super) fn season_balance_path(shop_id: &str) -> [&str; 5] {
    [ROOT, "shop", "seasonShop", shop_id, "coin"]
}

pub(super) fn stored_balance(state: &mut PlayerState, path: &[&str]) -> RuleResult<i64> {
    let value = some_or!(state.get(path), return Ok(0));
    value
        .as_i64()
        .filter(|balance| (0..=MAX_COUNT).contains(balance))
        .or_internal("卫戍商店认证余额无效")
}
