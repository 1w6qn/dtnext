use super::skins::{skin_goods, voucher_skin_offer_visible};
use super::*;

impl ShopTables {
    /// 复刻补货增加既有商品的总限购量，继续使用同一 goodId 的累计购买记录。
    pub(crate) fn rep_list_at(&self, now: i64) -> Value {
        let mut out = self.rep.clone();
        let increases = some_or!(
            out.as_object_mut()
                .and_then(|table| table.remove("stockIncreases")),
            return out
        );
        let goods = some_or!(
            out.get_mut("goodList").and_then(Value::as_array_mut),
            return out
        );
        for increase in increases.array_items() {
            let Some(changes) = increase.field_object("goods").filter(|_| {
                increase
                    .field_i64("startTime")
                    .is_some_and(|start| (1..=now).contains(&start))
            }) else {
                continue;
            };
            for good in goods.iter_mut() {
                let count = good
                    .field_str("goodId")
                    .and_then(|id| changes.get(id))
                    .and_then(Value::as_i64);
                let avail = good.field_i64("availCount").filter(|avail| *avail >= 0);
                if let Some((avail, count)) = avail.zip(count.filter(|count| *count > 0)) {
                    good["availCount"] = json!(avail.saturating_add(count));
                }
            }
        }
        if self.original {
            goods.retain(|r| r["availCount"].as_i64() != Some(0));
        }
        out
    }

    pub fn loaded_lists(&self) -> usize {
        [
            &self.low,
            &self.high,
            &self.classic,
            &self.extra,
            &self.lmtgs,
            &self.epgs,
            &self.rep,
            &self.skin,
            &self.cash,
            &self.gp,
            &self.furni,
        ]
        .iter()
        .filter(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        .count()
    }

    pub fn social_list(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
    ) -> Result<Value, &'static str> {
        let credit = self
            .credit_local
            .as_ref()
            .ok_or("信用交易所没有与当前资源匹配的信用商品与合同价目表。")?;
        crate::credit_shop::social_good_list(state, package, now, credit)
    }

    pub fn list_body(
        &self,
        kind: ShopListKind,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
        gacha: Option<&GachaTables>,
    ) -> Result<Value, &'static str> {
        let mut out = match kind {
            ShopListKind::Low => {
                let now = shelf_time(state, now);
                let mut out = self.low_at(now).into_owned();
                availability::low_catalog(&out, now)?;
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::High | ShopListKind::Classic => {
                let effective = self.exchange_at(kind, package, gacha, now);
                let mut out = copy_good_list(&effective, |rows| {
                    rows.iter()
                        .filter(|row| good_window_open(row, now))
                        .filter(|row| voucher_skin_offer_visible(row, package, state))
                        .cloned()
                        .collect()
                });
                ensure_array(&mut out, "goodList");
                if !out
                    .as_object()
                    .is_some_and(|map| map.get("progressGoodList").is_some_and(Value::is_object))
                {
                    set_field(&mut out, "progressGoodList", json!({}));
                }
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::Extra => {
                let mut out = self.exchange_at(kind, package, gacha, now).into_owned();
                ensure_array(&mut out, "goodList");
                // PRTS 采购凭证区按批次追加信物，缺少下一批货单时不能顺延旧商品。
                let last_click = state.get_i64_or_zero(&["shop", "ES", "lastClick"]);
                set_field(&mut out, "lastClick", json!(last_click));
                set_field(&mut out, "newFlag", json!([]));
                out
            }
            ShopListKind::Lmtgs => crate::limited_shop::list_body(self, gacha, now),
            ShopListKind::Epgs => {
                // 官方 EPGS 载荷只有 goodList（无 newFlag），字段原样透传。
                let mut out = self.epgs.clone();
                retain_open_goods(&mut out, now);
                ensure_array(&mut out, "goodList");
                out
            }
            ShopListKind::Rep => {
                let mut out = self.rep_list_at(now);
                retain_open_goods(&mut out, now);
                ensure_array(&mut out, "goodList");
                raise_avail_to_bought(&mut out, state, "REP");
                out
            }
            ShopListKind::Skin => {
                let mut out =
                    copy_good_list(&self.skin, |rows| skin_goods(rows, package, false, now));
                let mut blindboxes = Vec::new();
                if let Some(rows) = self.skin.field_array("gachaGoodList") {
                    let voucher = crate::shop_buy::review_skin_voucher_detail(package, self, now);
                    for row in rows
                        .iter()
                        .filter(|row| crate::shop_buy::blindbox_open(package, row, now))
                    {
                        if rows
                            .iter()
                            .filter(|other| other["goodId"] == row["goodId"])
                            .count()
                            != 1
                        {
                            continue;
                        }
                        let mut row = row.clone();
                        if let Some(fields) = row.as_object_mut() {
                            fields.remove("weights");
                            fields.insert(
                                "chooseSkinVoucherInfo".into(),
                                voucher.clone().unwrap_or(Value::Null),
                            );
                        }
                        if voucher.is_some() {
                            blindboxes.push(row);
                        }
                    }
                }
                set_field(&mut out, "gachaGoodList", Value::Array(blindboxes));
                out
            }
            ShopListKind::Cash => {
                let mut out = self.cash.clone();
                ensure_array(&mut out, "goodList");
                out
            }
            ShopListKind::Gp => self.gp_list(package, state, now),
            ShopListKind::Furni => {
                let mut out = self.furni.clone();
                if !out["goods"].is_array() || !out["groups"].is_array() {
                    return Err("家具商店缺少同版单品及套装货单（goods / groups），不能从家具图鉴推断售价。");
                }
                add_furni_image_lists(&mut out);
                out
            }
            ShopListKind::Social => self.social_list(package, state, now)?,
            ShopListKind::VoucherSkin => {
                let goods = match self.skin.get("goodList") {
                    Some(Value::Array(rows)) => Value::Array(skin_goods(rows, package, true, now)),
                    Some(other) => other.clone(),
                    None => Value::Array(Vec::new()),
                };
                Value::Object(Map::from_iter([("goodList".to_owned(), goods)]))
            }
        };
        self.apply_list_window(kind, &mut out, state, now);
        Ok(out)
    }

    pub(crate) fn low_at(&self, now: i64) -> std::borrow::Cow<'_, Value> {
        if self.original {
            return std::borrow::Cow::Owned(recurring::low(&self.low, now));
        }
        if !shop_window_ended(&self.low, now)
            && self.low["groups"]
                .as_array()
                .is_some_and(|groups| !groups.is_empty())
        {
            return std::borrow::Cow::Borrowed(&self.low);
        }
        low_local::catalog(&self.low_local, now).map_or(
            std::borrow::Cow::Borrowed(&self.low),
            std::borrow::Cow::Owned,
        )
    }

    fn apply_list_window(
        &self,
        kind: ShopListKind,
        value: &mut Value,
        state: &mut PlayerState,
        now: i64,
    ) {
        let policy = self
            .schedule
            .as_ref()
            .and_then(|schedule| schedule.list_window(kind))
            .unwrap_or_else(|| default_list_window(kind));
        match policy {
            ListWindowPolicy::PassThrough => {}
            ListWindowPolicy::ShopEnd => {
                if shop_window_ended(value, now) {
                    let goods = some_or!(
                        value.get_mut("goodList").and_then(Value::as_array_mut),
                        return
                    );
                    // 客户端用限购数减去已购数，已结束的分组仍需保留原商品。
                    let history = PurchaseHistory::load(state, store_key(kind));
                    let purchased = history.counts();
                    for good in goods {
                        if let Some(id) = good.field_str("goodId") {
                            let count = purchased.get(id).copied().unwrap_or(0);
                            good["availCount"] = json!(count);
                        }
                    }
                }
            }
            ListWindowPolicy::ActiveGoodList => retain_open_goods(value, now),
            ListWindowPolicy::ActiveGoodsAndGroups => {
                retain_open_array(value, "goods", now);
                retain_open_array(value, "groups", now);
            }
        }
    }
}

/// REP：`availCount` 抬到已购数量，避免客户端 `RemainCount = availCount - 已购` 为负。
fn raise_avail_to_bought(value: &mut Value, state: &mut PlayerState, store: &str) {
    let history = PurchaseHistory::load(state, store);
    let bought = history.counts();
    let goods = some_or!(
        value.get_mut("goodList").and_then(Value::as_array_mut),
        return
    );
    for good in goods {
        let map = some_or!(good.as_object_mut(), continue);
        let id = some_or!(map.field_str("goodId"), continue);
        let Some(&count) = bought.get(id) else {
            continue;
        };
        if map.field_i64("availCount").is_some_and(|cap| cap > 0 && count > cap) {
            map.insert("availCount".to_string(), json!(count));
        }
    }
}

fn copy_good_list(table: &Value, mut project: impl FnMut(&[Value]) -> Vec<Value>) -> Value {
    let Some(fields) = table.as_object() else {
        return table.clone();
    };
    Value::Object(
        fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "recall" | "reviewVoucherPeriods"))
            .map(|(key, value)| {
                let out = match (key.as_str(), value) {
                    ("goodList", Value::Array(rows)) => Value::Array(project(rows)),
                    _ => value.clone(),
                };
                (key.clone(), out)
            })
            .collect(),
    )
}

/// 家具商店：`Group.imageList` 补空数组（CS 类有该字段，静态数据无）。
fn add_furni_image_lists(value: &mut Value) {
    let groups = some_or!(
        value.get_mut("groups").and_then(Value::as_array_mut),
        return
    );
    for group in groups {
        if let Some(map) = group.as_object_mut() {
            map.entry("imageList".to_string())
                .or_insert_with(|| json!([]));
        }
    }
}
