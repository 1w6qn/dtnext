use dtnext_rules_core::prelude::*;

pub(super) fn low_catalog(table: &Value, now: i64) -> Result<(), &'static str> {
    const MISSING: &str = "资质凭证区缺少当前期货单（groups / groupsInfo / goodList）。";
    const INVALID: &str = "资质凭证区当期货单的分组、门槛或商品引用不完整。";
    let groups = table["groups"]
        .as_array()
        .filter(|groups| !groups.is_empty())
        .ok_or(MISSING)?;
    let gates = table["groupsInfo"].as_array().ok_or(MISSING)?;
    let goods = table["goodList"].as_array().ok_or(MISSING)?;
    let end = table["shopEndTime"]
        .as_i64()
        .filter(|v| *v > 0)
        .ok_or(MISSING)?;
    if now > end {
        return Err("资质凭证区货单已到期，未加载新一期；旧货单不能顺延。");
    }
    if table["type"].as_i64().is_none() || gates.len() != groups.len() {
        return Err(INVALID);
    }
    let mut period = None;
    let mut seen = std::collections::BTreeSet::new();
    let mut previous = None;
    for id in groups {
        let id = id.as_str().ok_or(INVALID)?;
        let (p, tier) = id.split_once("_Group_").ok_or(INVALID)?;
        if p.is_empty() || tier.is_empty() || period.is_some_and(|old| old != p) || !seen.insert(id)
        {
            return Err(INVALID);
        }
        period = Some(p);
        let threshold = gates
            .iter()
            .find(|row| row["groupId"].as_str() == Some(id))
            .and_then(|gate| gate["lggThreshold"].as_i64())
            .ok_or(INVALID)?;
        if previous.map_or(threshold != 0, |prior| threshold <= prior) {
            return Err(INVALID);
        }
        previous = Some(threshold);
    }
    if goods
        .iter()
        .any(|row| !row["groupId"].as_str().is_some_and(|id| seen.contains(id)))
    {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn unlocked_group(table: &Value, spent: i64) -> Option<&str> {
    table["groupsInfo"]
        .as_array()?
        .iter()
        .filter_map(|row| Some((row["lggThreshold"].as_i64()?, row["groupId"].as_str()?)))
        .filter(|(threshold, _)| *threshold <= spent)
        .max_by_key(|(threshold, _)| *threshold)
        .map(|(_, group)| group)
}

/// Prior to May 2026 each tier required every line of its preceding tier to sell out.
pub(crate) fn eligible_group<'a>(
    state: &mut PlayerState,
    table: &'a Value,
    now: i64,
    spent: i64,
) -> Option<&'a str> {
    if now >= 1777579200 {
        return unlocked_group(table, spent);
    }
    let groups = table["groups"].as_array()?;
    let mut current = groups.first()?.as_str()?;
    for pair in groups.windows(2) {
        let prev = pair[0].as_str()?;
        let goods: Vec<_> = table["goodList"]
            .array_items()
            .filter(|r| r["groupId"] == prev)
            .collect();
        if goods.is_empty()
            || !goods.iter().all(|r| {
                r["availCount"].as_i64().is_some_and(|n| n > 0)
                    && r.field_str("goodId").is_some_and(|id| {
                        super::bought_count(state, "LS", id) >= r["availCount"].i64_or_zero()
                    })
            })
        {
            break;
        }
        current = pair[1].as_str()?;
    }
    Some(current)
}

#[derive(Debug, Clone)]
pub(super) struct CreditShelf {
    pub(super) slots: usize,
    pub(super) prices: std::collections::BTreeMap<i64, i64>,
    pub(super) items: Vec<Value>,
}

impl super::ShopTables {
    pub fn bind_skin_windows(&mut self, package: &Package) -> RuleResult {
        if self.skin.get("windows").is_some() {
            let Some((skins, _, _, _)) = super::recurring::native_offers(self, package) else {
                return Err(RuleError::internal("时装售价表缺原包商店表"));
            };
            self.skin["goodList"] = Value::Array(skins);
            self.skin.as_object_mut().unwrap().remove("windows");
        }
        Ok(())
    }

    /// Resolve archived non-inferable quotations against this package, not the identity of the release.
    pub fn load_restored_local_shelves(&mut self, package: &Package) -> RuleResult<()> {
        if package
            .root_record(super::SHOP_TABLE, super::SHOP_CLIENT_CLASS)
            .is_none()
        {
            return Ok(());
        }
        let bytes = |bytes: &[u8]| -> RuleResult<Value> {
            dtnext_json::from_slice(bytes)
                .map_err(|e| RuleError::internal(format!("商店报价格式错误：{e}")))
        };
        macro_rules! quote {
            ($name:literal) => {
                bytes(include_bytes!(concat!("../../../../../data/shop/", $name)))?
            };
        }
        self.original = true;
        self.exchange_facts = quote!("recurring.json");
        self.low = quote!("LowGoodList.json");
        self.high = quote!("HighGoodList.json");
        self.classic = quote!("ClassicGoodList.json");
        self.extra = quote!("ExtraGoodList.json");
        self.epgs = quote!("EPGSGoodList.json");
        self.rep = quote!("RepGoodList.json");
        self.lmtgs = quote!("LMTGSGoodList.json");
        self.skin = quote!("SkinGoodList.json");
        self.gp = quote!("GPGoodList.json");
        self.furni = quote!("FurniGoodList.json");
        self.cash = quote!("CashGoodList.json");
        super::sanitize_cash_goods(&mut self.cash);
        super::recurring::bind(self, package)?;
        let rules = &self.exchange_facts["credit"];
        let rows = quote!("credit-shop-rows.json");
        let slots = rules["shelfSlots"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0)
            .or_internal("信用货架格数无效")?;
        let prices = rules["byUnlockSpend"]
            .as_object()
            .or_internal("信用合同报价缺失")?
            .iter()
            .map(|(threshold, price)| {
                let threshold = threshold
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n >= 0)
                    .or_internal("信用合同门槛无效")?;
                Ok((
                    threshold,
                    price
                        .as_i64()
                        .filter(|n| *n > 0)
                        .or_internal("信用合同报价无效")?,
                ))
            })
            .collect::<RuleResult<_>>()?;
        let mut items = Vec::new();
        for row in rows["rows"]
            .array_items()
            .flat_map(|group| group.array_items())
        {
            let id = row["id"].as_str().or_internal("信用商品没有物品编号")?;
            let count = row["count"]
                .as_i64()
                .filter(|n| *n > 0)
                .or_internal("信用商品数量无效")?;
            let price = row["originPrice"]
                .as_i64()
                .filter(|n| *n > 0)
                .or_internal("信用商品原价无效")?;
            let Some(meta) = package.record(
                dtnext_rules_core::tables::ITEM_TABLE,
                dtnext_rules_core::tables::ITEMS_CONTAINER,
                id,
            ) else {
                continue;
            };
            let Some(name) = meta.nonempty_str("Name") else {
                continue;
            };
            let Some(ty) = dtnext_rules_core::item::item_type_name(package, id) else {
                continue;
            };
            items.push(json!({"displayName":name, "originPrice":price,"price":price,"discount":0.0,
                "availCount":1,"allow95":row.field_bool("allow95").unwrap_or(false),"allow99":row.field_bool("allow99").unwrap_or(false),"item":{"id":id,"count":count,"type":ty}}));
        }
        if items.len() >= slots {
            self.credit_local = Some(CreditShelf {
                slots,
                prices,
                items,
            });
        }
        Ok(())
    }
}
