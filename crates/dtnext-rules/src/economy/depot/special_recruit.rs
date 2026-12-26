//! All purchases of a choose-one offer share one limit; each voucher has its own draw, never a standard-banner pity counter.
use super::*;
use dtnext_rules_core::tables::SHOP_CLIENT_TABLE;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Catalog {
    pub vouchers: BTreeMap<String, SpecialDraw>,
    offers: Vec<Offer>,
}
pub(crate) struct SpecialDraw {
    members: [Vec<String>; 4],
    rates: [u64; 4],
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfferConfig {
    #[serde(rename = "type")]
    kind: i64,
    price: i64,
    limit: i64,
    registered_from: Option<i64>,
    registered_before: Option<i64>,
    open: Option<i64>,
    end: Option<i64>,
    offer_days: Option<i64>,
    expires: Option<i64>,
    valid_days: Option<i64>,
}

pub(crate) struct Offer {
    config: OfferConfig,
    name: String,
    native_id: String,
    parent: String,
    children: Vec<(String, String)>,
}

pub(crate) fn catalog(pkg: &Package) -> Arc<Catalog> {
    pkg.cached_projection(|| build(pkg))
}
fn build(pkg: &Package) -> Catalog {
    let mut result = Catalog::default();
    let Ok(facts) =
        dtnext_json::from_slice::<Value>(include_bytes!("../../../../../data/shop/recurring.json"))
    else {
        return result;
    };
    for rule in facts["specialRecruit"].array_items() {
        let Some(lower) = rule
            .field_str("standardThrough")
            .and_then(|id| crate::gacha::historical_regular_union(pkg, id))
        else {
            continue;
        };
        let Some(rates) = rule["rarityRates"]
            .as_array()
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .and_then(|v| <[u64; 4]>::try_from(v).ok())
            .filter(|n| n.iter().sum::<u64>() == 100 && n.iter().all(|x| *x > 0))
        else {
            continue;
        };
        for config in rule["offers"].array_items() {
            let Some(id) = config.field_str("id") else {
                continue;
            };
            let Some(def) = pkg.record(SHOP_CLIENT_TABLE, "ShopGPDataDict", id) else {
                continue;
            };
            let Some(rel) = pkg.record(SHOP_CLIENT_TABLE, "ChooseShopRelations", id) else {
                continue;
            };
            let Some(list) = rel.list("OptionList") else {
                continue;
            };
            let (Some(prefix), Some(name), Some(native_id)) = (
                config.field_str("voucherPrefix"),
                def.nonempty_str("DisplayName"),
                def.nonempty_str("GiftPackageId"),
            ) else {
                continue;
            };
            if list.len() != 3 || rule["top"].as_array().map(Vec::len) != Some(list.len()) {
                continue;
            }
            let mut children = Vec::new();
            let mut vouchers = BTreeMap::new();
            for i in 0..list.len() {
                let Some(sku) = list.str(i) else { break };
                let Some(index) = sku
                    .rsplit_once("_v")
                    .map(|(_, n)| n)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n == i + 1)
                else {
                    break;
                };
                let voucher = format!("{prefix}{index}");
                if item_type_name(pkg, &voucher).as_deref() != Some("VOUCHER_CGACHA") {
                    break;
                }
                let Some(top) = rule["top"][i]
                    .as_array()
                    .and_then(|a| {
                        a.iter()
                            .map(|v| {
                                v.as_str()
                                    .filter(|id| crate::gacha::char_rarity(pkg, id) == Some(5))
                                    .map(str::to_owned)
                            })
                            .collect::<Option<Vec<_>>>()
                    })
                    .filter(|a| {
                        !a.is_empty()
                            && a.iter().collect::<std::collections::BTreeSet<_>>().len() == a.len()
                    })
                else {
                    break;
                };
                let members = [lower[0].clone(), lower[1].clone(), lower[2].clone(), top];
                vouchers.insert(voucher.clone(), SpecialDraw { members, rates });
                children.push((sku.to_owned(), voucher));
            }
            if children.len() == list.len() {
                let Ok(config) = serde_json::from_value::<OfferConfig>(config.clone()) else {
                    continue;
                };
                result.offers.push(Offer {
                    config,
                    name: name.into(),
                    native_id: native_id.into(),
                    parent: id.into(),
                    children,
                });
                result.vouchers.extend(vouchers);
            }
        }
    }
    result
}
impl Catalog {
    pub(crate) fn option(&self, child: &str) -> Option<(&Offer, &str)> {
        self.offers.iter().find_map(|o| {
            o.children
                .iter()
                .find(|c| c.0 == child)
                .map(|c| (o, c.1.as_str()))
        })
    }
}
impl Offer {
    pub(crate) fn ledger(&self) -> &'static str {
        if self.config.kind > 0 {
            "conditionChoose"
        } else {
            "choose"
        }
    }
    pub(crate) fn window(&self, state: &mut PlayerState, now: i64) -> Option<(i64, i64)> {
        let reg = state.get_i64_or_zero(&["status", "registerTs"]);
        if reg <= 0
            || reg > now
            || self.config.registered_from.is_some_and(|ts| reg < ts)
            || self.config.registered_before.is_some_and(|ts| reg >= ts)
        {
            return None;
        }
        let start = self.config.open.unwrap_or(reg);
        let end = self.config.end
            .or_else(|| reg.checked_add(self.config.offer_days?.checked_mul(86400)?))?;
        (now >= start && now < end).then_some((start, end))
    }
    pub(crate) fn expiry(&self, now: i64) -> Option<i64> {
        self.config.expires
            .or_else(|| now.checked_add(self.config.valid_days?.checked_mul(86400)?))
    }
    pub(crate) fn can_choose(&self, state: &mut PlayerState, child: &str) -> bool {
        let info = state
            .get(&["shop", "GP", self.ledger(), "info"])
            .unwrap_or(Value::Null);
        let mut used = 0i64;
        for row in info.array_items() {
            let (Some(id), Some(n)) = (row.field_str("id"), row.field_i64("count")) else {
                continue;
            };
            if n <= 0 {
                continue;
            }
            if id == self.parent || self.children.iter().any(|c| c.0 == id) {
                if id != self.parent && id != child {
                    return false;
                }
                used = used.saturating_add(n);
            }
        }
        used < self.config.limit
    }
    fn native_view(&self, pkg: &Package, state: &mut PlayerState, now: i64) -> Option<Value> {
        let (start, end) = self.window(state, now)?;
        let options:Vec<_>=self.children.iter().enumerate().filter(|(_,c)|self.can_choose(state,&c.0)).map(|(i,(sku,voucher))|
            json!({"goodId":sku,"OptionId":sku.strip_prefix(&(self.parent.clone()+"_")).unwrap_or(sku),"orderNum":i+1,
            "item":{"id":voucher,"type":"VOUCHER_CGACHA","count":1}})).collect();
        if options.is_empty() {
            return None;
        }
        let first = options[0]["item"]["id"].as_str()?;
        let desc = pkg
            .record(ITEM_TABLE, ITEMS_CONTAINER, first)?
            .str("Usage")?;
        Some(
            json!({"goodId":self.parent,"giftPackageId":self.native_id,"displayName":self.name,"options":options,
            "type":self.config.kind,"price":self.config.price,"originPrice":self.config.price,"currencyUnit":"CASH","currencyAvailableList":["CASH"],
            "availCount":self.config.limit,"discount":0,"startDateTime":start,"endDateTime":end-1,"priority":0,"sortId":0,"tab":["Tab_permPackage_24"],
            "items":[],"gpTicketIdList":[],"desc":desc,"itemDisplayDesc":desc,"itemDisplayNum":1,"specialItemInfos":{}}),
        )
    }
}
pub(crate) fn groups(pkg: &Package, state: &mut PlayerState, now: i64) -> (Vec<Value>, Vec<Value>) {
    let mut plain = Vec::new();
    let mut conditional = Vec::new();
    for offer in &catalog(pkg).offers {
        if let Some(v) = offer.native_view(pkg, state, now) {
            if offer.ledger() == "choose" {
                plain.push(v)
            } else {
                conditional.push(v)
            }
        }
    }
    (plain, conditional)
}
impl SpecialDraw {
    pub(crate) fn draw(&self, seed: &mut u64) -> Vec<&str> {
        let guaranteed = crate::random::next_u64(seed) % 10;
        (0..10)
            .map(|i| {
                let rank = if i == guaranteed {
                    3
                } else {
                    let x = crate::random::next_u64(seed) % 100;
                    let mut total = 0;
                    self.rates
                        .iter()
                        .position(|rate| {
                            total += rate;
                            x < total
                        })
                        .unwrap_or(3)
                };
                let set = &self.members[rank];
                set[(crate::random::next_u64(seed) % set.len() as u64) as usize].as_str()
            })
            .collect()
    }
}
pub(crate) fn detail(pkg: &Package, id: &str) -> Option<Value> {
    let catalog = catalog(pkg);
    let draw = catalog.vouchers.get(id)?;
    let pool = draw.members.iter().enumerate().rev().flat_map(|(rank, ids)| {
        ids.iter().map(move |id| {
            let ch = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
            let job = ch.enum_name("Profession", dtnext_data::enums::PROFESSION_CATEGORY)?;
            let name = ch.str("Name")?;
            let rate = draw.rates[rank] as f64 / 100.0 / ids.len() as f64;
            Some(json!({"charId":id,"charName":name,"rarity":rank+2,"professionName":job,"weight":1,
                "dedicatedRate":0.0,"rateLockRatio":0.0,"computedRate":rate}))
        })
    }).collect::<Option<Vec<_>>>()?;
    let rates: Vec<_> = draw
        .rates
        .iter()
        .enumerate()
        .rev()
        .map(|(i, v)| json!({"rarity":i+2,"rate":(*v as f64)/100.0}))
        .collect();
    Some(
        json!({"voucherId":id,"voucherType":"PickUpVoucherWith6","hasSecurity":true,"securityRarity":5,"pickNum":10,"pool":pool,"rarityRateList":rates,"startTime":-1,"endTime":-1,"detailData":{"availCharInfo":{"perAvailList":draw.members.iter().enumerate().rev().map(|(rank,ids)|json!({"rarityRank":rank+2,"charIdList":ids,"totalPercent":draw.rates[rank] as f64/100.0})).collect::<Vec<_>>()},"upCharInfo":{"perCharList":[]},"weightUpCharInfoList":[],"limitedChar":[],"gachaObjList":[]}}),
    )
}
