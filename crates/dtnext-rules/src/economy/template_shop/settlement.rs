use super::*;
use crate::act21side::economy::{ORIGINAL_SHOP, RERUN_SHOP};

mod conversion;
mod quote;

struct Purchase<'a> {
    tables: &'a TemplateShopTables,
    request: &'a TemplateShopPurchase,
    package: Option<&'a Package>,
    now: i64,
    shop: &'a Value,
    edition: Option<&'a str>,
    act9d0_edition: Option<(&'a Package, &'a str)>,
    mainss_rewards: Option<mainss::ShopRewards>,
    story_shop: Option<&'a str>,
    firework_edition: Option<&'static str>,
}

struct Listing<'a> {
    good: &'a Value,
    group: &'a Value,
    entry: Map<String, Value>,
}

struct Wallet {
    balance: i64,
    mirrors: Vec<Vec<String>>,
    currency: Option<(&'static str, &'static str)>,
}

struct Exchange<'a> {
    price: i64,
    stock: Stock<'a>,
    rewards: Vec<RewardBundle>,
}

enum Stock<'a> {
    Normal { total: i64 },
    Progress { id: &'a str, next: Progress },
}

impl TemplateShopTables {
    pub(super) fn buy_good(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        purchase: &TemplateShopPurchase,
        mut preview: Option<&mut preview::Quote>,
    ) -> RuleResult<BuyOutcome> {
        let windows = shop_windows(package)?;
        let context = Purchase::prepare(self, state, package, now, purchase, windows.as_deref())?;
        let listing = context.listing(state, preview.as_deref_mut())?;
        let wallet = context.wallet(state, &listing.entry)?;
        if let Some(view) = preview.as_deref_mut() {
            view.balance = Some(wallet.balance);
            view.status = "条件未满足";
        }
        let mut exchange = context.quote(state, &listing, preview.as_deref_mut())?;
        let remaining = context.balance_after(&wallet, exchange.price, preview.as_deref_mut())?;
        exchange.rewards = context.convert_rewards(state, exchange.rewards)?;
        if let Some(view) = preview {
            view.status = "可兑换";
            return Ok(BuyOutcome { items: Vec::new() });
        }
        context.settle(state, listing.entry, wallet, exchange, remaining)
    }
}

fn log_rejection(shop: &Value, phase: &'static str) {
    if shop["dtnextAct9d0Wallet"].as_bool() == Some(true) {
        tracing::warn!(phase, "local act9d0 template shop purchase rejected");
    }
}

impl<'a> Purchase<'a> {
    fn prepare(
        tables: &'a TemplateShopTables,
        state: &mut PlayerState,
        package: Option<&'a Package>,
        now: i64,
        request: &'a TemplateShopPurchase,
        windows: Option<&'a ShopWindows>,
    ) -> RuleResult<Self> {
        let shop_id = request.shop_id.as_str();
        if !(1..=i64::from(i32::MAX)).contains(&request.count) {
            return Err(purchase_rejected());
        }
        if matches!(
            shop_id,
            volcano_event::ORIGINAL_SHOP | volcano_event::RERUN_SHOP
        ) && !volcano_event::entered(state)
        {
            return Err(purchase_rejected());
        }
        if matches!(shop_id, ACT19_ORIGINAL_SHOP_ID | ACT19_RERUN_SHOP_ID)
            && !crate::act19side::entered(state)
        {
            return Err(purchase_rejected());
        }
        let shop = tables.shops.get(shop_id).ok_or_else(purchase_rejected)?;
        let window = windows.and_then(|index| index.unique_open(shop_id, now));
        let edition = window.map(|window| window.activity_id.as_str());
        if !open_for_edition(shop, now, window) {
            log_rejection(shop, "shop_window");
            return Err(purchase_rejected());
        }
        let act9d0_edition = package.and_then(|package| {
            Some((
                package,
                crate::act9d0::edition_for_shop(package, shop_id, now)?,
            ))
        });
        if act9d0_edition.is_some_and(|(package, id)| !crate::act9d0::entered(state, package, id)) {
            log_rejection(shop, "unlock_stage");
            return Err(purchase_rejected());
        }
        let mainss_rewards = mainss::ShopRewards::for_shop(shop_id);
        if mainss_rewards.is_some() {
            let package = package.ok_or_else(purchase_rejected)?;
            if !crate::mainss::sync_shop(state, package, now, shop_id)? {
                return Err(purchase_rejected());
            }
        }
        if let Some((edition, _, _)) = act46side::CURRENCIES
            .into_iter()
            .find(|(_, shop, _)| *shop == shop_id)
        {
            if package.and_then(|package| crate::act46side::edition_at(package, now, true))
                != Some(edition)
                || !stage_cleared(state, crate::act46side::MAIN_ENTRY)
            {
                return Err(purchase_rejected());
            }
            crate::act46side::currency::sync(state, edition)?;
        }
        let story_shop = match package {
            Some(package) => match story_collection::prepare_shop(state, package, shop_id, now)? {
                ShopAccess::Closed => return Err(purchase_rejected()),
                ShopAccess::Open(id) => Some(id),
                ShopAccess::Unrelated => None,
            },
            None => None,
        };
        if shop_id == crate::act32side::SHOP {
            let package = package
                .filter(|package| crate::act32side::rewarding(package, now))
                .ok_or_else(purchase_rejected)?;
            if !crate::act32side::unlocked(state) {
                return Err(purchase_rejected());
            }
            crate::act32side::sync_currency(state, package, now)?;
        }
        let firework_edition = act38side::edition(shop_id);
        if let Some(edition) = firework_edition {
            if !crate::act38side::entry_unlocked(state)
                || !package.is_some_and(|package| {
                    crate::act38side::edition_at(package, now, true) == Some(edition)
                })
            {
                return Err(purchase_rejected());
            }
        }
        if matches!(
            shop_id,
            ACT11D0_SHOP_ID
                | ACT5SRE_SHOP_ID
                | ORIGINAL_SHOP
                | RERUN_SHOP
                | lone_trail::ORIGINAL_SHOP
                | lone_trail::RERUN_SHOP
                | ACT29_ORIGINAL_SHOP_ID
                | ACT29_RERUN_SHOP_ID
                | act42side_economy::ORIGINAL_SHOP
                | act42side_economy::RERUN_SHOP
                | ACT44_ORIGINAL_SHOP_ID
                | ACT44_RERUN_SHOP_ID
                | act45side::SHOP_ID
        ) && !stage_cleared(state, "main_01-10")
        {
            return Err(purchase_rejected());
        }
        if shop_id == crate::act36side::SHOP {
            if !package.is_some_and(|package| crate::act36side::rewarding(package, now))
                || !crate::act36side::entered(state)
            {
                return Err(purchase_rejected());
            }
            crate::act36side::sync_coin(state)?;
        }
        if let Some(entry) = SideStory::for_shop(shop_id) {
            if !entry.can_purchase(state, package, now) {
                return Err(purchase_rejected());
            }
            entry.wallet.credit(state, 0)?;
        }
        Ok(Self {
            tables, request, package, now, shop, edition, act9d0_edition,
            mainss_rewards, story_shop, firework_edition,
        })
    }

    fn listing(
        &self,
        state: &mut PlayerState,
        preview: Option<&mut preview::Quote>,
    ) -> RuleResult<Listing<'a>> {
        let shop_id = self.request.shop_id.as_str();
        let good_id = self.request.good_id.as_str();
        let shop = self.shop;
        let now = self.now;
        let Some(group) = shop["shopGroup"].object_values()
            .find(|group| group["shopGood"].get(good_id).is_some())
        else {
            log_rejection(shop, "catalog_key");
            return Err(purchase_rejected());
        };
        let good = &group["shopGood"][good_id];
        if shop_id == crate::activity_checkin::year5::SHOP_ID {
            crate::activity_checkin::year5::refresh(state, crate::activity_checkin::year5::ID)?;
        }
        let entry = purchase_entry(state, shop_id)?;
        if !group_unlocked(&entry, shop, group, now) {
            log_rejection(shop, "group_lock");
            if let Some(view) = preview {
                view.status = if group["endTime"].as_i64().is_some_and(|t| t > 0 && now > t) {
                    "分组已结束"
                } else if group["startTime"].as_i64().is_some_and(|t| t > now) {
                    "分组未开放"
                } else {
                    "先兑完前一组"
                };
            }
            return Err(purchase_rejected());
        }
        if shop["dtnextAct9d0Wallet"].as_bool() == Some(true) {
            let Some((package, edition)) = self.package.and_then(|package| {
                self.tables.local_act9d0_shop(Some(package), shop_id, now)
                    .map(|edition| (package, edition))
            }) else {
                log_rejection(shop, "wallet_edition");
                return Err(purchase_rejected());
            };
            if !local_act9d0_good_supported(package, edition, shop, group, good) {
                log_rejection(shop, "unsupported_good");
                return Err(purchase_rejected());
            }
        }
        Ok(Listing { good, group, entry })
    }

    fn wallet(&self, state: &mut PlayerState, entry: &Map<String, Value>) -> RuleResult<Wallet> {
        let shop_id = self.request.shop_id.as_str();
        let currency = crate::act44side::currency_for_shop(shop_id);
        let mut mirrors = Vec::new();
        let coin = if let Some(edition) = self.firework_edition {
            crate::act38side::currency_balance(state, edition)
        } else if let Some((activity_id, item_id)) = currency {
            crate::act44side::currency_balance(state, activity_id, item_id, shop_id)
        } else {
            mirrors = coin_mirrors(state, self.package, shop_id, self.now)?;
            let coin = entry
                .field_i64("coin")
                .filter(|coin| *coin >= 0)
                .or_internal("模板商店余额无效")?;
            for path in &mirrors {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                RuleError::internal_if(
                    state.get_i64(&path) != Some(coin),
                    "模板商店与活动余额不一致",
                )?;
            }
            coin
        };
        Ok(Wallet { balance: coin, mirrors, currency })
    }

    fn balance_after(
        &self,
        wallet: &Wallet,
        price: i64,
        mut preview: Option<&mut preview::Quote>,
    ) -> RuleResult<i64> {
        let coin = wallet.balance;
        if let Some(view) = preview.as_deref_mut() {
            view.price = Some(price);
            if price > 0 {
                view.maximum = view.maximum.min(coin / price);
            }
        }
        let Some(remaining) = coin.checked_sub(price).filter(|coin| *coin >= 0) else {
            log_rejection(self.shop, "wallet_balance");
            if let Some(view) = preview {
                view.status = "余额不足";
            }
            return Err(purchase_rejected());
        };
        Ok(remaining)
    }

    fn settle(
        &self,
        state: &mut PlayerState,
        mut entry: Map<String, Value>,
        wallet: Wallet,
        exchange: Exchange<'_>,
        remaining: i64,
    ) -> RuleResult<BuyOutcome> {
        let shop_id = self.request.shop_id.as_str();
        let good_id = self.request.good_id.as_str();
        let count = self.request.count;
        let package = self.package;
        let now = self.now;
        let Exchange { price, stock, rewards } = exchange;
        let mainss_items = match (&self.mainss_rewards, package, rewards.as_slice()) {
            (Some(shop), Some(package), [reward]) => shop.grant(state, package, now, reward)?,
            _ => None,
        };
        let items = match mainss_items {
            Some(items) => items.iter().map(template_item).collect(),
            None => grant_template_rewards(state, package, now, &rewards)?,
        };
        let erato = matches!(stock, Stock::Progress { id: act38side::ERATO_PROGRESS, .. });
        match stock {
            Stock::Normal { total } => record_bought(&mut entry, good_id, total),
            Stock::Progress { id, next } => next.store(&mut entry, id),
        }
        entry.insert("coin".to_string(), json!(remaining));
        state.set_value(&[ROOT, shop_id], Value::Object(entry))?;
        if let Some((activity_id, item_id)) = wallet.currency {
            state.inventory_set(item_id, remaining)?;
            state.set_i64(
                &["activity", "TYPE_ACT44SIDE", activity_id, "coin"],
                remaining,
            )?;
        }
        if let Some(edition) = self.firework_edition {
            crate::act38side::sync_currency(state, edition)?;
        }
        if self.firework_edition == Some(crate::act38side::ORIGINAL) && erato {
            refresh_firework_exchange(state)?;
        }
        for path in wallet.mirrors {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            state.set_i64(&path, remaining)?;
        }
        let medals =
            crate::medal_progress::record_shop_spend_medals(state, package, now, shop_id, price)?;
        crate::system_push::enqueue_medals(state, medals)?;
        if let (Some(package), Some(activity_id)) = (package, self.story_shop) {
            crate::system_push::settle_activity_medals(state, package, now, activity_id)?;
        }
        crate::journey_receipts::record(
            state,
            crate::journey_receipts::Receipt {
                at: now,
                kind: "shop".into(),
                subject: format!("{shop_id}/{good_id}"),
                action: format!("兑换 {count} 份 · 消耗 {price}"),
                amounts: vec![("活动代币".into(), wallet.balance, remaining)],
                gifts: items
                    .iter()
                    .filter_map(|row| {
                        Some((row["id"].as_str()?.to_owned(), row["count"].as_i64()?))
                    })
                    .collect(),
                ..Default::default()
            },
        )?;
        Ok(BuyOutcome { items })
    }
}
