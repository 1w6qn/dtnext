use super::*;
use crate::PoolInfo;

pub(super) struct PoolOffers<'a> {
    pub(super) rows: &'a mut Vec<Value>,
    pub(super) pool: &'a PoolInfo,
    pub(super) start: i64,
    pub(super) pkg: &'a Package,
    pub(super) prefix: &'static str,
}

impl PoolOffers<'_> {
    pub(super) fn append_goods(mut self, facts: &Value, high: bool, now: i64) {
        let pool = self.pool;
        let pkg = self.pkg;
        let pool_id = pool.pool_id.as_str();
        let core = matches!(
            pool.rule_type.as_str(),
            "CLASSIC" | "CLASSIC_DOUBLE" | "FESCLASSIC"
        );
        if high || core {
            self.contracts(
                &facts["contracts"][pool_id],
                high && core,
                contract_prices(high, now),
            );
        }
        if matches!(pool.rule_type.as_str(), "FESCLASSIC" | "CLASSIC_ATTAIN") {
            let item = "classic_gacha_10";
            if let Some(ty) = item_type_name(pkg, item) {
                self.append(
                    if high { 7 } else { 4 },
                    item,
                    if high { 60 } else { 700 },
                    1,
                    item_name(pkg, item),
                    &ty,
                );
            }
        }
        if high && facts["contracts"].get(pool_id).is_some() && !core {
            self.rotation(facts["rotations"].get(pool_id));
        }
    }

    fn contracts(&mut self, terms: &Value, offset_slots: bool, prices: [i64; 2]) {
        let pool = self.pool;
        let pool_id = pool.pool_id.as_str();
        let pkg = self.pkg;
        // 常驻中坚的进店顺序取自 DynMeta，普通 UP 列表没有这个顺序保证。
        let main = [pool.main_6_rarity_char_id.as_str(), pool.main_5_rarity_char_id.as_str()];
        for (i, slot) in [(0, 1), (1, 2)] {
            let named = terms[i].as_str()
                .or_else(|| (!main[i].is_empty()).then_some(main[i]))
                .filter(|id| dtnext_rules_core::character::char_rarity(pkg, id) == Some(if i == 0 { 5 } else { 4 }));
            let dynamic = if pool.rule_type == "FESCLASSIC" {
                pkg.record(
                    dtnext_rules_core::tables::GACHA_TABLE,
                    "FesGachaPoolRelateItem",
                    pool_id,
                )
                .and_then(|r| {
                    r.nonempty_str(if i == 0 {
                        "RarityRank6ItemId"
                    } else {
                        "RarityRank5ItemId"
                    })
                })
            } else {
                None
            };
            let Some(item) = named.or(dynamic) else {
                continue;
            };
            let ty = if named.is_some() {
                "CHAR".to_owned()
            } else {
                let Some(t) = item_type_name(pkg, item) else {
                    continue;
                };
                t
            };
            let price = prices[i];
            self.append(
                if offset_slots { slot + 2 } else { slot },
                item,
                price,
                1,
                char_name(pkg, item).or_else(|| item_name(pkg, item)),
                &ty,
            );
        }
    }

    fn rotation(&mut self, rotation: Option<&Value>) {
        let pkg = self.pkg;
        if let Some(ty) = item_type_name(pkg, "32001") {
            self.append(12, "32001", 15, 30, item_name(pkg, "32001"), &ty);
        }
        if let Some(rotation) = rotation {
            let mut slot = 13;
            for (tier, price) in [(5, 35), (6, 135)] {
                for role in rotation["tokens"].array_items().filter_map(Value::as_str) {
                    let item = format!("tier{tier}_{role}");
                    if let Some(ty) = item_type_name(pkg, &item) {
                        self.append(slot, &item, price, 4, item_name(pkg, &item), &ty);
                        slot += 1;
                    }
                }
            }
            for (item, n) in rotation["materials"].object_entries() {
                if let Some((ty, price)) = item_type_name(pkg, item).zip(n.as_i64()) {
                    self.append(slot, item, price, -1, item_name(pkg, item), &ty);
                    slot += 1;
                }
            }
        }
    }

    fn append(
        &mut self,
        slot: i64,
        item: &str,
        price: i64,
        limit: i64,
        display: Option<&str>,
        ty: &str,
    ) {
        let pool = self.pool;
        if self
            .rows
            .iter()
            .any(|r| r["item"]["id"] == item && r["goodStartTime"] == self.start)
        {
            return;
        }
        let prefix = self.prefix;
        let pool_id = &pool.pool_id;
        let id = format!("{prefix}_{pool_id}_{slot}");
        self.rows.push(json!({
            "goodId":id, "displayName":display,
            "priority":if slot <= 4 {1} else {2}, "number":slot, "goodType":"NORMAL",
            "item":{"id":item,"type":ty,"count":1}, "progressGoodId":null,
            "price":price,"originPrice":price,"discount":0, "availCount":limit,
            "goodStartTime":self.start,"goodEndTime":pool.end_time,
        }));
    }
}

fn contract_prices(high: bool, now: i64) -> [i64; 2] {
    if high {
        [180, 45]
    } else if now >= 1_746_043_200 {
        [1800, 450]
    } else {
        [2000, 500]
    }
}
