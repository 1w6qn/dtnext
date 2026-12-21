use serde_json::{json, Map, Value};

// 货单列为物品 ID、类型、单份数量、单价、库存，-1 表示不限购。
pub(super) type Offer = (&'static str, &'static str, i64, i64, i64);

pub(super) const fn material(id: &'static str, price: i64, stock: i64) -> Offer {
    (id, "MATERIAL", 1, price, stock)
}

pub(super) const fn furniture(id: &'static str, price: i64) -> Offer {
    (id, "FURN", 1, price, 1)
}

pub(super) const PRICES_200: [i64; 5] = [200, 240, 280, 320, 360];
pub(super) const PRICES_250: [i64; 5] = [250, 300, 350, 400, 450];

pub(super) struct Token {
    pub progress_id: &'static str,
    pub item: &'static str,
    pub name: &'static str,
    pub prices: [i64; 5],
}

pub(super) struct Group {
    offers: &'static [Offer],
    pub tokens: &'static [Token],
    pub furniture: &'static [Offer],
}

impl Group {
    pub(super) fn new(offers: &'static [Offer]) -> Self {
        Self {
            offers,
            tokens: &[],
            furniture: &[],
        }
    }
}

pub(super) fn rarity_shop(
    shop: &str,
    name: &str,
    coin: &str,
    start: i64,
    end: i64,
    group_start: Option<i64>,
    groups: &[Group],
) -> Value {
    let edition = shop.strip_prefix("shop_").expect("内置活动商店编号");
    let mut shop = json!({
        "shopId": shop, "shopName": name, "type": "SHOP_RARITY_GROUP",
        "price": {"id": coin, "type": "ACTIVITY_ITEM", "count": 1},
        "startTime": start, "endTime": end, "allPriceDict": [],
        "accumulativePrizeGoods": {},
    });
    shop["shopGroup"] = Value::Object(shop_groups(edition, group_start, groups, Fields::Compact));
    shop
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fields {
    Compact,
    Nullable,
}

fn good_header(id: &str, sort: i64, kind: &str, fields: Fields) -> Value {
    let mut good = json!({"goodId": id});
    if fields == Fields::Nullable {
        good["displayName"] = Value::Null;
    }
    good["sortId"] = sort.into();
    good["goodType"] = kind.into();
    good
}

pub(super) fn shop_groups(
    edition: &str, group_start: Option<i64>, groups: &[Group], fields: Fields,
) -> Map<String, Value> {
    let mut shop_groups = Map::new();
    let mut sort = 0;
    for (index, group) in groups.iter().enumerate() {
        let number = index + 1;
        let group_id = format!("{edition}_tag_{number}");
        let mut goods = Map::new();
        let mut progress = Map::new();
        for token in group.tokens {
            let tiers = token
                .prices
                .into_iter()
                .enumerate()
                .map(|(index, price)| {
                    json!({
                        "order": index + 1, "price": price, "displayName": token.name,
                        "item": {"id": token.item, "type": "MATERIAL", "count": 1},
                    })
                })
                .collect();
            progress.insert(token.progress_id.to_owned(), Value::Array(tiers));
            sort += 1;
            let id = format!("{edition}_{sort}");
            let mut good = good_header(&id, sort, "PROGRESS", fields);
            if fields == Fields::Nullable {
                good["item"] = Value::Null;
            }
            good["progressGoodId"] = token.progress_id.into();
            good["price"] = 0.into();
            good["availCount"] = 0.into();
            goods.insert(id, good);
        }
        for &(item, kind, count, price, stock) in group.offers.iter().chain(group.furniture) {
            sort += 1;
            let id = format!("{edition}_{sort}");
            let mut good = good_header(&id, sort, "NORMAL", fields);
            if fields == Fields::Nullable {
                good["progressGoodId"] = Value::Null;
            }
            good["item"] = json!({"id": item, "type": kind, "count": count});
            good["price"] = price.into();
            good["availCount"] = stock.into();
            goods.insert(id, good);
        }
        let mut data = json!({"shopGroupId": group_id, "sortId": number});
        if fields == Fields::Nullable {
            data["preGroup"] = Value::Null;
        }
        if let Some(time) = group_start {
            data["startTime"] = json!(time);
        }
        if fields == Fields::Nullable {
            data["lockDesc"] = Value::Null;
        }
        data["shopGood"] = Value::Object(goods);
        data["progressGoods"] = Value::Object(progress);
        shop_groups.insert(group_id, data);
    }
    shop_groups
}
