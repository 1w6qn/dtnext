use super::*;
use dtnext_rules_core::tables::BUILDING_TABLE;

mod furniture;
mod skins;

pub(in super::super) struct NativeOffers {
    pub(in super::super) skins: Vec<Value>,
    gifts: Vec<Value>,
    pieces: Vec<Value>,
    sets: Vec<Value>,
}

struct Recommendation<'a> {
    start: i64,
    end: i64,
    order: i64,
    template: Option<Record<'a>>,
}

impl NativeOffers {
    pub(in super::super) fn load(t: &ShopTables, pkg: &Package) -> RuleResult<Self> {
        let shop = pkg.root(SHOP_TABLE).or_internal("缺少原包商店表")?;
        let mut gifts = BTreeMap::new();
        let mut furniture = furniture::FurnitureOffers::default();
        let building = pkg.root(BUILDING_TABLE).and_then(|r| r.table("CustomData"));
        let mut skins = skins::offers(&t.skin, pkg)?;
        let recommendations = shop.list("RecommendList").or_internal("缺少商店推荐列表")?;
        for i in 0..recommendations.len() {
            let tag = recommendations.table(i).or_internal("商店推荐记录无效")?;
            let start = tag.require_i64("StartDatetime")?;
            let end = tag.require_i64("EndDatetime")?;
            if start <= 0 || end <= start {
                continue;
            }
            let recommendation = Recommendation {
                start,
                end,
                order: tag.require_i64("OrderNum")?,
                template: tag.table("TemplateParam"),
            };
            for rec in tag.records("GroupList").flat_map(|g| g.records("DataList")) {
                let Some(id) = rec.nonempty_str("Param1") else {
                    continue;
                };
                match rec.require_enum("Cmd", "enum__Torappu_ShopRouteTarget")? {
                    "SKINSHOP" => {
                        if let Some(row) = rec
                            .nonempty_str("SkinId")
                            .and_then(|skin| skins.get_mut(&(skin.to_owned(), start)))
                        {
                            row["goodId"] = json!(id);
                            row["slotId"] = json!(recommendation.order);
                        }
                    }
                    "GIFTPACKAGE" => {
                        if let Some(gift) = recommendation.gift(t, pkg, id)? {
                            gifts.insert(id.to_owned(), gift);
                        }
                    }
                    "FURNSHOP" => furniture.add(t, building, &recommendation, id)?,
                    _ => {}
                }
            }
        }
        Ok(Self {
            skins: skins.into_values().collect(),
            gifts: gifts.into_values().collect(),
            pieces: furniture.pieces.into_values().collect(),
            sets: furniture.sets.into_values().collect(),
        })
    }

    pub(super) fn merge_into(self, t: &mut ShopTables) {
        t.skin["goodList"] = Value::Array(self.skins);
        if let Some(fields) = t.skin.as_object_mut() {
            fields.remove("windows");
            fields.remove("recall");
        }
        merge(&mut t.gp, "oneTimeGP", self.gifts, "goodId");
        merge(&mut t.furni, "goods", self.pieces, "goodId");
        merge(&mut t.furni, "groups", self.sets, "packageId");
    }
}

fn merge(table: &mut Value, field: &str, rows: Vec<Value>, key: &str) {
    if !table[field].is_array() {
        table[field] = json!([]);
    }
    let dest = table[field].as_array_mut().unwrap();
    let keys: BTreeSet<_> = rows.iter().filter_map(|row| row.field_str(key)).collect();
    dest.retain(|r| r.field_str(key).is_some_and(|id| !keys.contains(id)));
    dest.extend(rows);
}

impl Recommendation<'_> {
    fn gift(&self, t: &ShopTables, pkg: &Package, id: &str) -> RuleResult<Option<Value>> {
        let Some(terms) = t.exchange_facts["giftContents"]
            .get(id)
            .and_then(Value::as_object)
        else {
            return Ok(None);
        };
        let Some(param) = self
            .template
            .and_then(|r| r.table("NormalGiftParam"))
            .filter(|r| r.str("GoodId") == Some(id))
        else {
            return Ok(None);
        };
        let Some(def) = pkg
            .record(SHOP_TABLE, SHOP_GP_CONTAINER, id)
            .filter(|r| r.nonempty_str("DisplayName") == param.nonempty_str("GiftPackageName"))
        else {
            return Ok(None);
        };
        let Some(items) = rewards(pkg, terms.iter()) else {
            return Ok(None);
        };
        let Some(price) = param.i64("Price").filter(|x| *x > 0) else {
            return Ok(None);
        };
        let Some(limit) = param.i64("AvailCount").filter(|x| *x > 0) else {
            return Ok(None);
        };
        Ok(Some(json!({
            "goodId": id,
            "giftPackageId": def.str("GiftPackageId"),
            "displayName": def.str("DisplayName"),
            "priority": self.order,
            "availCount": limit,
            "currencyUnit": "CASH",
            "currencyAvailableList": ["CASH"],
            "price": price,
            "originPrice": price,
            "discount": 0,
            "items": items,
            "specialItemInfos": {},
            "tab": [],
            "startDateTime": param.require_i64("ShowStartTs")?,
            "endDateTime": param.require_i64("ShowEndTs")?,
        })))
    }
}
