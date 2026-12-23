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

#[derive(Debug, Clone)]
pub(super) struct CreditShelf {
    pub(super) slots: usize,
    pub(super) prices: std::collections::BTreeMap<i64, i64>,
    pub(super) items: Vec<Value>,
}

impl super::ShopTables {
    /// 仓库随版本冻结的本机目录，不冒充官服个人货架或新的绿票期次。
    /// 只装载已核对的这三家，不导入现金/付费商品、历史期次或玩家收据。
    pub fn load_restored_local_shelves(&mut self, package: &Package) -> RuleResult<()> {
        let manifest: Value = dtnext_json::from_slice(include_bytes!(
            "../../../../../data/rule-data/editions/26-12-16-17-03-02-23582173/manifest.json"
        ))
        .map_err(|err| RuleError::internal(format!("本机商店版本索引无效：{err}")))?;
        if manifest["contentHash"].as_str() != Some(package.content_hash.as_str())
            || !package.release.as_ref().is_some_and(|rel| {
                rel.res_version.as_deref() == manifest["resVersion"].as_str()
                    && rel.client_version.as_deref() == manifest["clientVersion"].as_str()
            })
        {
            return Ok(());
        }
        let read = |bytes: &[u8]| -> RuleResult<Value> {
            dtnext_json::from_slice(bytes)
                .map_err(|err| RuleError::internal(format!("本机商店货单无效：{err}")))
        };
        let mut low = read(include_bytes!(
            "../../../../../data/shop/local-low-shelf.json"
        ))?;
        let valid_items = low["items"].as_array().is_some_and(|rows| {
            rows.iter().all(|row| {
                let item = &row["item"];
                item["id"]
                    .as_str()
                    .and_then(|id| dtnext_rules_core::item::item_type_name(package, id))
                    .as_deref()
                    .is_some_and(|ty| Some(ty) == item["type"].as_str())
            })
        });
        if valid_items {
            self.low_local = low.take();
        }

        let mut furni = read(include_bytes!(
            "../../../../../data/shop/FurniGoodList.json"
        ))?;
        let known = crate::load_furniture_index(package);
        let rows = furni["goods"]
            .as_array_mut()
            .or_internal("家具货单缺少单品")?;
        rows.retain(|row| row["furniId"].as_str().is_some_and(|id| known.contains(id)));
        let offer_ids: std::collections::BTreeSet<String> = rows
            .iter()
            .filter_map(|row| row["goodId"].as_str().map(str::to_owned))
            .collect();
        let groups = furni["groups"]
            .as_array_mut()
            .or_internal("家具货单缺少套装")?;
        groups.retain(|group| {
            group["goodList"].as_array().is_some_and(|rows| {
                rows.iter().all(|row| {
                    row["goodId"]
                        .as_str()
                        .is_some_and(|id| offer_ids.contains(id))
                })
            }) && group["eventGoodList"].as_array().is_none_or(|rows| {
                rows.iter()
                    .all(|row| row["furniId"].as_str().is_some_and(|id| known.contains(id)))
            })
        });
        if !offer_ids.is_empty() {
            self.furni = furni;
        }

        let rules = read(include_bytes!(
            "../../../../../data/rule-data/editions/26-12-16-17-03-02-23582173/credit-shop-rules.json"
        ))?;
        let rows = read(include_bytes!(
            "../../../../../data/shop/credit-shop-rows.json"
        ))?;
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
            items.push(json!({"displayName":format!("【本机】{name}"), "originPrice":price,"price":price,"discount":0.0,
                "availCount":1,"item":{"id":id,"count":count,"type":ty}}));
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
