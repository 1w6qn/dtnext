//! Edition-specific quote and reward adapters. Existing native eligibility and conversion rules remain separate.

pub(super) mod authored {
    // 仅为新建满档模拟有限库存兑换。补充活动币与成功购买须同时生效。
    use super::super::*;
    use dtnext_rules_core::prelude::*;
    use std::collections::BTreeMap;

    type Grants = BTreeMap<String, (i64, i64)>;

    impl TemplateShopTables {
        pub(crate) fn seed_authored_event_exchanges(
            &self,
            state: &mut PlayerState,
            package: &Package,
            now: i64,
        ) -> RuleResult {
            self.settle_authored_events(state, package, now).map(drop)
        }

        fn settle_authored_events(
            &self,
            state: &mut PlayerState,
            package: &Package,
            now: i64,
        ) -> RuleResult<Grants> {
            let mut totals = Grants::new();
            for (shop_id, shop) in &self.shops {
                let edition = some_or!(
                    self.local_act9d0_shop(Some(package), shop_id, now),
                    continue
                );
                if !crate::act9d0::entered(state) {
                    continue;
                }
                let token = some_or!(crate::act9d0::token(package, edition), continue);
                let groups = some_or!(shop["shopGroup"].as_object(), continue);
                for _ in 0..=groups.len() {
                    let mut changed = false;
                    for group in groups.values() {
                        for (good_id, good) in group["shopGood"].object_entries() {
                            if !local_act9d0_good_supported(package, edition, shop, group, good) {
                                continue;
                            }
                            let steps = if good["goodType"] == "PROGRESS" {
                                good["progressGoodId"]
                                    .as_str()
                                    .and_then(|id| group["progressGoods"][id].as_array())
                                    .map_or(0, Vec::len)
                            } else {
                                1
                            };
                            for _ in 0..steps {
                                let entry = match state.get(&[ROOT, shop_id]) {
                                    Some(Value::Object(entry)) => entry,
                                    _ => Map::new(),
                                };
                                if !group_unlocked(&entry, shop, group, now) {
                                    break;
                                }
                                let (count, price) = some_or!(
                                    remaining_exchange(&entry, group, good_id, good)?,
                                    break
                                );
                                let mut purchase = state.fork();
                                let available = entry
                                    .field_i64("coin")
                                    .unwrap_or(0)
                                    .checked_add(state.get_i64_or_zero(&["inventory", token]))
                                    .filter(|amount| *amount >= 0)
                                    .ok_or_else(|| {
                                        RuleError::internal("Invalid authored activity wallet")
                                    })?;
                                let supplement = price.saturating_sub(available).max(0);
                                if !crate::act9d0::grant_currency(
                                    &mut purchase,
                                    package,
                                    now,
                                    &RewardBundle::new(token, supplement, "ACTIVITY_ITEM"),
                                )? {
                                    break;
                                }
                                let request = TemplateShopPurchase {
                                    shop_id: shop_id.clone(),
                                    good_id: good_id.clone(),
                                    count,
                                };
                                match purchase_template_shop_good(
                                    PlayerEdit::new(&mut purchase),
                                    Some(package),
                                    self,
                                    now,
                                    &request,
                                ) {
                                    Ok(_) => {
                                        changed = true;
                                        *state = purchase;
                                        let totals = totals.entry(shop_id.clone()).or_default();
                                        totals.0 += price;
                                        totals.1 += supplement;
                                    }
                                    Err(RuleError::BadRequest(_)) => break,
                                    Err(err) => return Err(err),
                                }
                            }
                        }
                    }
                    if !changed {
                        break;
                    }
                }
            }
            Ok(totals)
        }
    }

    fn remaining_exchange(
        entry: &Map<String, Value>,
        group: &Value,
        good_id: &str,
        good: &Value,
    ) -> RuleResult<Option<(i64, i64)>> {
        if good["goodType"] == "NORMAL" {
            // Nonpositive stock is unlimited; never consume it in a template.
            let limit = good["availCount"].as_i64().or_internal("模板商店库存无效")?;
            let bought = bought_count(entry, good_id);
            if !(1..=i64::from(i32::MAX)).contains(&limit) || bought < 0 || bought >= limit {
                return Ok(None);
            }
            let count = limit - bought;
            let price = configured_price(good)?
                .checked_mul(count)
                .or_internal("Authored activity exchange cost overflow")?;
            return Ok(Some((count, price)));
        }
        let id = some_or!(good["progressGoodId"].as_str(), return Ok(None));
        let progress = Progress::read(entry, id);
        if progress.count != 0 {
            return Ok(None);
        }
        let Some(tier) = group["progressGoods"][id]
            .array_items()
            .find(|tier| tier["order"].as_i64() == Some(progress.order))
        else {
            return Ok(None);
        };
        Ok(Some((1, configured_price(tier)?)))
    }
}

pub(crate) mod act38side {
    //! 狂欢夜集市使用既有目录。首开返场商品与其他获取渠道共享持有状态。

    use crate::act38side::{shop_currency, ORIGINAL, RERUN};
    pub(in super::super) use crate::crisis::shop::{erato_order, ERATO_PROGRESS};

    pub(in super::super) fn edition(shop_id: &str) -> Option<&'static str> {
        [ORIGINAL, RERUN]
            .into_iter()
            .find(|edition| shop_currency(edition).is_some_and(|(shop, _)| shop == shop_id))
    }
}

pub(super) mod mainss {
    use crate::grant::grant_activity_rewards;
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::DISPLAY_META_TABLE;

    pub(in super::super) const EP15_SHOP: &str = "shop_act2mainss";
    const EP15: &str = "act2mainss";
    const AP_SAMPLE: &str = "ap_supply_lt_010";

    pub(in super::super) struct ShopRewards {
        activity: &'static str,
        pack: &'static str,
        supply: &'static str,
        ap_expiry: i64,
    }

    impl ShopRewards {
        pub(in super::super) fn for_shop(shop: &str) -> Option<Self> {
            // 三期小样实际有效期取各自活动货单所载日期，与商店关停时间不同。
            let (activity, pack, supply, ap_expiry) = match shop {
                EP15_SHOP => (EP15, "itempack_main_1", "randomMaterial_11", 1_746_388_799),
                "shop_act3mainss" => (
                    "act3mainss",
                    "itempack_main_2",
                    "randomMaterial_12",
                    1_762_718_399,
                ),
                "shop_act4mainss" => (
                    "act4mainss",
                    "itempack_main_3",
                    "randomMaterial_13",
                    1_780_257_599,
                ),
                _ => return None,
            };
            Some(Self {
                activity,
                pack,
                supply,
                ap_expiry,
            })
        }

        pub(in super::super) fn owned(
            &self,
            state: &mut PlayerState,
            reward: &RewardBundle,
        ) -> bool {
            match reward.item_type.as_str() {
                "CHAR_SKIN" => return state.owns_skin(&reward.id),
                "HOME_THEME" => state.get_i64(&["homeTheme", "themes", &reward.id, "unlock"]),
                _ => None,
            }
            .is_some_and(|value| value > 0)
        }

        pub(in super::super) fn grant(
            &self,
            state: &mut PlayerState,
            package: &Package,
            now: i64,
            reward: &RewardBundle,
        ) -> RuleResult<Option<Vec<RewardBundle>>> {
            let rewards = match (reward.item_type.as_str(), reward.id.as_str()) {
                ("HOME_THEME", "tm_mainline_1") if self.activity == EP15 && reward.count == 1 => {
                    let themes = package
                        .root(DISPLAY_META_TABLE)
                        .and_then(|root| root.table("HomeBackgroundData"))
                        .and_then(|root| root.list("ThemeList"));
                    if !themes.is_some_and(|themes| {
                        (0..themes.len()).any(|index| {
                            themes.table(index).and_then(|row| row.str("Id"))
                                == Some(reward.id.as_str())
                        })
                    }) {
                        return Err(RuleError::internal("离解复合商店界面主题配置缺失"));
                    }
                    state.set_i64(&["homeTheme", "themes", &reward.id, "unlock"], now)?;
                    return Ok(Some(vec![reward.clone()]));
                }
                ("AP_SUPPLY", AP_SAMPLE) => vec![reward.clone()],
                ("ITEM_PACK", id) if id == self.pack => {
                    // 这三种礼包在内容包中没有仓库分类。兑换时按配置展开到可用的物品实例。
                    let items = reward.unpack(package)?;
                    if items.len() != 2
                        || !items
                            .iter()
                            .any(|item| item.id == AP_SAMPLE && item.item_type == "AP_SUPPLY")
                        || !items
                            .iter()
                            .any(|item| item.id == self.supply && item.item_type == "VOUCHER_MGACHA")
                    {
                        return Err(RuleError::internal("主题曲商店补给箱配置无效"));
                    }
                    items
                }
                _ => return Ok(None),
            };
            let valid_ap_sample = package
                .ap_supply(AP_SAMPLE)
                .is_some_and(|supply| {
                    supply.bool("HasTs") == Some(true) && supply.i64("Ap").is_some_and(|ap| ap > 0)
                });
            RuleError::internal_if(!valid_ap_sample, "主题曲商店应急理智小样配置无效")?;
            let expiries = json!({(AP_SAMPLE): self.ap_expiry});
            grant_activity_rewards(
                state,
                package,
                now,
                self.activity,
                &rewards,
                Some(&expiries),
            )
            .map(Some)
        }
    }
}

pub(super) mod preview {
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
}
