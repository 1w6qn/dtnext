use super::*;

pub(super) fn catalog(t: &ShopTables, pkg: &Package) -> Value {
    let mut shop = ExtraShop {
        pkg,
        archived: &t.extra["goodList"],
        rows: Vec::new(),
    };
    shop.append_contracts(&t.exchange_facts["redContracts"]);
    for (item, start) in [("32001", "2019-05-01"), ("STORY_REVIEW_COIN", "2021-10-15")] {
        if let Some(mut row) = shop.archived_good(item).cloned() {
            row["goodStartTime"] = json!(date(start));
            shop.rows.push(row);
        }
    }
    shop.append_tokens(&t.exchange_facts["redTokens"]);
    if let Some(row) = shop.archived_good("mod_unlock_token").cloned() {
        shop.rows.push(row);
    }
    json!({"goodList": shop.rows})
}

struct ExtraShop<'a> {
    pkg: &'a Package,
    archived: &'a Value,
    rows: Vec<Value>,
}

struct Sale {
    start: i64,
    end: i64,
    shop_type: i64,
    limit: i64,
}

impl Sale {
    fn new(term: &Value, shop_type: i64, limit: i64) -> Option<Self> {
        let start = date(term[0].as_str()?)?;
        let end = term[1].as_str().and_then(date).map_or(-1, |n| n - 1);
        Some(Self { start, end, shop_type, limit })
    }

    fn good(
        &self,
        id: String,
        name: Option<&str>,
        price: i64,
        slot: usize,
        item: RewardBundle,
    ) -> Value {
        json!({
            "goodId": id, "displayName": name, "originPrice": price,
            "price": price, "discount": 0, "slotId": slot,
            "goodStartTime": self.start, "goodEndTime": self.end,
            "availCount": self.limit, "newFlagTimeStamp": self.start,
            "shopType": self.shop_type, "item": item,
        })
    }
}

impl ExtraShop<'_> {
    fn archived_good(&self, item: &str) -> Option<&Value> {
        self.archived
            .array_items()
            .find(|row| row["item"]["id"] == item)
    }

    fn archived_id(&self, item: &str) -> Option<String> {
        self.archived_good(item)?
            .field_str("goodId")
            .map(str::to_owned)
    }

    fn append_contracts(&mut self, terms: &Value) {
        for (index, term) in terms.array_items().enumerate() {
            let Some(sale) = Sale::new(term, 1, if index == 0 { 1 } else { 6 }) else {
                continue;
            };
            for (slot, price) in [(2, 150), (3, 600)] {
                let Some(id) = term[slot].as_str() else {
                    continue;
                };
                let Some(name) = char_name(self.pkg, id) else {
                    continue;
                };
                let good = self
                    .archived_id(id)
                    .unwrap_or_else(|| format!("ES_contract_{id}"));
                let item = RewardBundle::new(id, 1, "CHAR");
                self.rows.push(sale.good(good, Some(name), price, (8 - index) * 2 + slot, item));
            }
        }
    }

    fn append_tokens(&mut self, terms: &Value) {
        for (index, term) in terms.array_items().enumerate() {
            let Some(sale) = Sale::new(term, 2, 4) else {
                continue;
            };
            let mut sequence = 0;
            for (slot, rarity, price) in [(2, 4, 45), (3, 5, 180), (4, 6, 720)] {
                for job in term[slot].str_or_empty().split_whitespace() {
                    sequence += 1;
                    let item = format!("tier{rarity}_{job}");
                    let Some(token) = reward(self.pkg, &item, 1) else {
                        continue;
                    };
                    let archived = if index == 2 {
                        self.archived_id(&item)
                    } else {
                        None
                    };
                    let id = archived.unwrap_or_else(|| format!("ES_token_{}_{item}", sale.start));
                    let name = item_name(self.pkg, &item);
                    self.rows.push(sale.good(id, name, price, 30 + sequence, token));
                }
            }
        }
    }
}
