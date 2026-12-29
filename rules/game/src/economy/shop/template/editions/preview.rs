use super::super::*;
use dtnext_rules_core::prelude::*;

pub(in super::super) struct Quote {
    pub status: &'static str,
    pub price: Option<i64>,
    pub balance: Option<i64>,
    pub maximum: i64,
    pub redeemed: Option<i64>,
    pub limit: Option<i64>,
    pub item: Option<String>,
    pub units: Option<i64>,
}

const PAGE: usize = 6;

fn valid_id(id: &str) -> bool {
    (1..=42).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn name<'a>(id: &'a str, shop: &'a Value) -> &'a str {
    shop["shopName"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
}

impl TemplateShopTables {
    pub fn player_exchange(
        &self,
        state: &PlayerState,
        package: &Package,
        now: i64,
        selection: &str,
        allowed: impl Fn(&str) -> bool,
    ) -> Option<Value> {
        if selection.is_empty() {
            let mut active = self
                .shops
                .iter()
                .filter(|(id, shop)| valid_id(id) && matches!(shop_open(id, shop, Some(package), now), Ok(true)))
                .map(|(id, shop)| json!({"id":id,"name":name(id,shop)}))
                .collect::<Vec<_>>();
            active.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            return Some(
                json!({"serverTime":now,"contentHash":package.content_hash,"shops":active}),
            );
        }
        let (offset, id) = selection.split_once('_')?;
        let offset = offset
            .parse::<usize>()
            .ok()
            .filter(|v| *v <= 999_999 && *v % PAGE == 0)?;
        let shop = self.shops.get(id)?;
        if !valid_id(id) || !shop_open(id, shop, Some(package), now).ok()? {
            return None;
        }
        let mut goods = Vec::new();
        for (group_id, group) in shop["shopGroup"].as_object()? {
            for (good_id, good) in group["shopGood"].object_entries() {
                goods.push((
                    group["sortId"].as_i64(),
                    group_id,
                    good["sortId"].as_i64(),
                    good_id,
                    good,
                ));
            }
        }
        goods.sort_by_key(|(a, b, c, d, _)| (*a, *b, *c, *d));
        let total = goods.len();
        let rows = goods.into_iter().skip(offset).take(PAGE).map(|(_,_,_,key,good)| {
            let mut view = Quote {
                status: "未解锁", price: configured_price(good).ok().filter(|_| good["goodType"]=="NORMAL"),
                balance: None, maximum: 1, redeemed: None, limit: None,
                item: good["item"]["id"].as_str().map(str::to_owned), units: good["item"]["count"].as_i64(),
            };
            if !allowed(key) {
                view.status = "暂停兑换";
            } else {
                // Some activity wallets mirror inventory before validation. Each row gets a fresh fork.
                let purchase = TemplateShopPurchase { shop_id: id.to_owned(), good_id: key.clone(), count: 1 };
                let mut snapshot = state.fork();
                if let Err(RuleError::Internal(_)) = self.buy_good(
                    &mut snapshot, Some(package), now, &purchase, Some(&mut view)
                ) { view.status = "余额或货单待核对"; }
            }
            let max = if view.status == "可兑换" {view.maximum.max(0)} else {0};
            json!({"id":key,"name":good["displayName"].as_str(),"item":view.item,"units":view.units,
                "step":good["goodType"]=="PROGRESS","redeemed":view.redeemed,"limit":view.limit,
                "price":view.price,"balance":view.balance,"max":max,"status":view.status})
        }).collect::<Vec<_>>();
        Some(
            json!({"serverTime":now,"contentHash":package.content_hash,"id":id,"name":name(id,shop),
            "token":shop["price"]["id"].as_str(),"offset":offset,"total":total,"pageSize":PAGE,"rows":rows}),
        )
    }
}
