//! Validate and apply activity shop quotes against the selected edition in a candidate state.

use super::*;

impl TemplateShopTables {
    pub(super) fn buy_good(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        purchase: &TemplateShopPurchase,
        mut preview: Option<&mut preview::Quote>,
    ) -> RuleResult<BuyOutcome> {
        let shop_id = purchase.shop_id.as_str();
        let good_id = purchase.good_id.as_str();
        let count = purchase.count;
        if !(1..=i64::from(i32::MAX)).contains(&count) {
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
        let shop = self.shops.get(shop_id).ok_or_else(purchase_rejected)?;
        let windows = shop_windows(package);
        let edition = windows
            .as_ref()
            .and_then(|index| index.unique_open(shop_id, now))
            .map(|window| window.activity_id.as_str());
        let local_act9d0 = shop["dtnextAct9d0Wallet"].as_bool() == Some(true);
        let log_rejection = |phase| {
            if local_act9d0 {
                tracing::warn!(phase, "local act9d0 template shop purchase rejected");
            }
        };
        if !shop_open(shop_id, shop, package, now) {
            log_rejection("shop_window");
            return Err(purchase_rejected());
        }
        let act9d0_edition = package.and_then(|package| {
            Some((
                package,
                crate::act9d0::edition_for_shop(package, shop_id, now)?,
            ))
        });
        if act9d0_edition.is_some_and(|(package, id)| !crate::act9d0::entered(state, package, id)) {
            log_rejection("unlock_stage");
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
        use crate::act21side::economy::{ORIGINAL_SHOP, RERUN_SHOP};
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
        if shop_id == crate::act36side::SHOP
            && (!package.is_some_and(|package| crate::act36side::rewarding(package, now))
                || !crate::act36side::entered(state))
        {
            return Err(purchase_rejected());
        }
        if shop_id == crate::act36side::SHOP {
            crate::act36side::sync_coin(state)?;
        }
        if let Some(entry) = SideStory::for_shop(shop_id) {
            if !entry.can_purchase(state, package, now) {
                return Err(purchase_rejected());
            }
            entry.wallet.credit(state, 0)?;
        }
        let Some((group_id, group, good)) = find_good(shop, good_id) else {
            log_rejection("catalog_key");
            return Err(purchase_rejected());
        };
        if shop_id == crate::activity_checkin::year5::SHOP_ID {
            crate::activity_checkin::year5::refresh(state, crate::activity_checkin::year5::ID)?;
        }
        let mut root = state.get(&[ROOT]).unwrap_or_else(|| json!({}));
        let mut entry = purchase_entry(&mut root, shop_id)?;
        if !group_unlocked(&entry, shop, group_id, now) {
            log_rejection("group_lock");
            if let Some(view) = preview.as_deref_mut() {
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
        if local_act9d0 {
            let Some((package, edition)) = package.and_then(|package| {
                self.local_act9d0_shop(Some(package), shop_id, now)
                    .map(|edition| (package, edition))
            }) else {
                log_rejection("wallet_edition");
                return Err(purchase_rejected());
            };
            if !local_act9d0_good_supported(package, edition, shop, group, good) {
                log_rejection("unsupported_good");
                return Err(purchase_rejected());
            }
        }
        let currency = crate::act44side::currency_for_shop(shop_id);
        let mut mirrors = Vec::new();
        let coin = if let Some(edition) = firework_edition {
            crate::act38side::currency_balance(state, edition)
        } else if let Some((activity_id, item_id)) = currency {
            crate::act44side::currency_balance(state, activity_id, item_id, shop_id)
        } else {
            mirrors = coin_mirrors(state, package, shop_id, now);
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
        let mut rewards = Vec::new();
        if let Some(view) = preview.as_deref_mut() {
            view.balance = Some(coin);
            view.status = "条件未满足";
        }
        let (price, progress, bought) = match good.field_str("goodType") {
            Some("PROGRESS") => {
                // 原生阶梯详情每次只购买一档；info 不记录阶梯次数。
                if count != 1 {
                    return Err(purchase_rejected());
                }
                let progress_id = good
                    .field_str("progressGoodId")
                    .filter(|id| !id.is_empty())
                    .or_internal("模板商店阶梯 id 缺失")?;
                let tiers = group
                    .get("progressGoods")
                    .and_then(|map| map.get(progress_id))
                    .and_then(Value::as_array)
                    .filter(|tiers| !tiers.is_empty())
                    .or_internal("模板商店阶梯定义缺失")?;
                if entry
                    .get("progressInfo")
                    .and_then(|map| map.get(progress_id))
                    .is_some_and(|record| {
                        record.field_i64("order").is_none() || record.field_i64("count").is_none()
                    })
                {
                    return Err(RuleError::internal("模板商店阶梯存档无效"));
                }
                let (mut order, consumed) = progress_state(&entry, progress_id);
                if consumed != 0 {
                    if consumed == 1 {
                        if let Some(view) = preview.as_deref_mut() {
                            view.status = "已兑完";
                            view.redeemed = Some(tiers.len() as i64);
                            view.limit = view.redeemed;
                        }
                    }
                    return Err(purchase_rejected());
                }
                if firework_edition == Some(crate::act38side::ORIGINAL)
                    && progress_id == act38side::ERATO_PROGRESS
                {
                    order = order.max(act38side::erato_order(state));
                }
                // 按显式 order 查找，不依赖数组顺序或普通商品购买记录。
                let mut orders = std::collections::BTreeSet::new();
                for tier in tiers {
                    let order = tier
                        .field_i64("order")
                        .filter(|order| (1..=i64::from(i32::MAX)).contains(order))
                        .or_internal("模板商店阶梯顺序无效")?;
                    RuleError::internal_if(!orders.insert(order), "模板商店阶梯顺序重复")?;
                }
                let tier = tiers
                    .iter()
                    .find(|tier| tier.field_i64("order") == Some(order))
                    .ok_or_else(purchase_rejected)?;
                let next_order = orders
                    .range((std::ops::Bound::Excluded(order), std::ops::Bound::Unbounded))
                    .next()
                    .copied();
                let price = configured_price(tier)?;
                if let Some(view) = preview.as_deref_mut() {
                    view.redeemed = Some(orders.range(..order).count() as i64);
                    view.limit = Some(orders.len() as i64);
                    view.item = tier["item"]["id"].as_str().map(str::to_owned);
                    view.units = tier["item"]["count"].as_i64();
                }
                rewards.push(item_bundle(
                    tier.get("item").or_internal("模板商店阶梯奖励缺失")?,
                )?);
                (
                    price,
                    Some((
                        progress_id,
                        next_order.unwrap_or(order),
                        i64::from(next_order.is_none()),
                    )),
                    None,
                )
            }
            Some("NORMAL") => {
                let bought = bought_count(&entry, good_id);
                if let Some(view) = preview.as_deref_mut() {
                    view.redeemed = Some(bought);
                    view.limit = good["availCount"].as_i64().filter(|v| *v > 0);
                    if view.limit.is_some_and(|n| bought >= n) {
                        view.status = "已兑完";
                    }
                }
                let total = bought
                    .checked_add(count)
                    .filter(|total| bought >= 0 && *total <= i64::from(i32::MAX))
                    .ok_or_else(purchase_rejected)?;
                let avail = good
                    .field_i64("availCount")
                    .or_internal("模板商店限购配置缺失")?;
                if avail > 0 && total > avail {
                    return Err(purchase_rejected());
                }
                let price = configured_price(good)?
                    .checked_mul(count)
                    .ok_or_else(purchase_rejected)?;
                let mut reward = item_bundle(good.get("item").or_internal("模板商店奖励缺失")?)?;
                let skin = reward.item_type == "CHAR_SKIN";
                let repeat_skin = package
                    .zip(edition)
                    .and_then(|(pkg, id)| {
                        dtnext_rules_core::reward::positive_replication_exchange(
                            pkg, id, &reward.id,
                        )
                    })
                    .filter(|(limit, _)| *limit == 1);
                let already_owned_skin = skin && crate::shop_buy::owns_skin(state, &reward.id);
                let unique_skin = skin;
                if mainss_rewards
                    .as_ref()
                    .is_some_and(|shop| shop.owned(state, &reward))
                    || skin && (count != 1 || already_owned_skin && repeat_skin.is_none())
                {
                    if let Some(view) = preview.as_deref_mut() {
                        view.status = "已经拥有";
                    }
                    return Err(purchase_rejected());
                }
                if let Some(view) = preview.as_deref_mut() {
                    let bound = i64::from(i32::MAX);
                    let cap = if avail > 0 { avail.min(bound) } else { bound };
                    view.maximum = if unique_skin {
                        1
                    } else {
                        (cap - bought).min(bound / reward.count)
                    };
                }
                let amount = reward
                    .count
                    .checked_mul(count)
                    .filter(|n| *n <= i64::from(i32::MAX))
                    .ok_or_else(purchase_rejected)?;
                if already_owned_skin {
                    let (_, vouchers) = repeat_skin.ok_or_else(purchase_rejected)?;
                    reward = RewardBundle::new("REP_COIN", vouchers, "REP_COIN");
                }
                let amount = if already_owned_skin {
                    reward.count
                } else {
                    amount
                };
                let conversion = if shop_id == ACT12_RERUN_SHOP_ID && reward.item_type == "FURN" {
                    self.act12sre_furniture_conversion(&root, package, &reward, bought, amount)?
                } else {
                    None
                };
                reward.count = amount;
                if let Some((converted, tokens)) = conversion {
                    reward.count -= converted;
                    rewards.push(tokens);
                }
                if reward.count > 0 {
                    rewards.push(reward);
                }
                (price, None, Some(total))
            }
            _ => return Err(RuleError::internal("模板商店商品类型无效")),
        };
        if let Some(view) = preview.as_deref_mut() {
            view.price = Some(price);
            if price > 0 {
                view.maximum = view.maximum.min(coin / price);
            }
        }
        let Some(remaining) = coin.checked_sub(price).filter(|coin| *coin >= 0) else {
            log_rejection("wallet_balance");
            if let Some(view) = preview.as_deref_mut() {
                view.status = "余额不足";
            }
            return Err(purchase_rejected());
        };
        if let [reward] = rewards.as_slice() {
            if reward.item_type == "FURN" {
                let content = || package.or_internal("复刻商店家具需要内容包");
                let converted = match shop_id {
                    ACT5SRE_SHOP_ID => Some(crate::act11d0::replicate_furniture(
                        state,
                        content()?,
                        reward,
                    )?),
                    "shop_act20sre" => Some(crate::act20side::replicate_furniture(
                        state,
                        content()?,
                        reward,
                    )?),
                    RERUN_SHOP => Some(crate::act21side::economy::replicate_furniture(
                        state,
                        content()?,
                        reward,
                    )?),
                    lone_trail::RERUN_SHOP => Some(crate::act25side::replicate_furniture(
                        state,
                        content()?,
                        reward,
                    )?),
                    volcano_event::RERUN_SHOP => {
                        Some(volcano_event::convert_furniture(state, content()?, reward)?)
                    }
                    ACT44_RERUN_SHOP_ID => Some(crate::act44side::replicate_reward(
                        state,
                        content()?,
                        crate::act44side::RERUN,
                        reward,
                    )?),
                    _ => {
                        let edition = match shop_id {
                            ACT19_RERUN_SHOP_ID => Some(crate::act19side::RERUN),
                            ACT29_RERUN_SHOP_ID => Some(crate::act29side::RERUN),
                            act42side_economy::RERUN_SHOP => Some(act42side_economy::RERUN),
                            act46side::RERUN_SHOP => Some(crate::act46side::RERUN),
                            _ if shop_id != ACT12_RERUN_SHOP_ID
                                && shop_id != act13d5::RERUN_SHOP
                                && shop_id != crate::act17side::REISSUE_SHOP
                                && shop_id != "shop_act13sre"
                                && act9d0_edition.is_none() =>
                            {
                                edition.filter(|edition| {
                                    package.is_some_and(|p| {
                                        dtnext_rules_core::reward::has_furniture_conversion(
                                            p, edition, &reward.id,
                                        )
                                    })
                                })
                            }
                            _ => None,
                        };
                        edition
                            .map(|id| {
                                dtnext_rules_core::reward::replicate_furniture(
                                    state,
                                    content()?,
                                    id,
                                    reward,
                                )
                            })
                            .transpose()?
                    }
                };
                if let Some(converted) = converted {
                    rewards = converted;
                }
            }
        }
        if shop_id == act13d5::RERUN_SHOP {
            if let Some(package) = package {
                rewards = rewards
                    .into_iter()
                    .flat_map(|reward| crate::act13d5::rerun_rewards(package, state, reward))
                    .collect();
            }
        }
        if let Some((package, edition)) = act9d0_edition {
            let mut converted = Vec::with_capacity(rewards.len());
            for reward in rewards {
                if reward.item_type == "FURN"
                    && dtnext_rules_core::reward::has_furniture_conversion(
                        package, edition, &reward.id,
                    )
                {
                    converted.extend(dtnext_rules_core::reward::replicate_furniture(
                        state, package, edition, &reward,
                    )?);
                } else {
                    converted.push(reward);
                }
            }
            rewards = converted;
        }
        act13side::convert_rewards(
            state,
            package,
            shop_id,
            self.shops.get(act13side::ORIGINAL),
            &mut rewards,
        )?;
        if shop_id == crate::act17side::REISSUE_SHOP
            && rewards.iter().any(|reward| reward.item_type == "FURN")
        {
            let package = package.or_internal("苦鳞酒馆的复刻家具需要内容包")?;
            rewards = rewards
                .iter()
                .flat_map(|reward| {
                    crate::act17side::convert_repeat_reward(
                        state,
                        package,
                        crate::act17side::REISSUE,
                        reward,
                    )
                })
                .collect();
        }
        if let Some(view) = preview {
            view.status = "可兑换";
            return Ok(BuyOutcome { items: Vec::new() });
        }
        let mainss_items = match (&mainss_rewards, package, rewards.as_slice()) {
            (Some(shop), Some(package), [reward]) => shop.grant(state, package, now, reward)?,
            _ => None,
        };
        let items = match mainss_items {
            Some(items) => items.iter().map(template_item).collect(),
            None => grant_template_rewards(state, package, now, &rewards)?,
        };
        if let Some((id, order, consumed)) = progress {
            store_progress(&mut entry, id, order, consumed);
        }
        if let Some(total) = bought {
            record_bought(&mut entry, good_id, total);
        }
        entry.insert("coin".to_string(), json!(remaining));
        state.set_value(&[ROOT, shop_id], Value::Object(entry))?;
        if let Some((activity_id, item_id)) = currency {
            state.inventory_set(item_id, remaining)?;
            state.set_i64(
                &["activity", "TYPE_ACT44SIDE", activity_id, "coin"],
                remaining,
            )?;
        }
        if let Some(edition) = firework_edition {
            crate::act38side::sync_currency(state, edition)?;
        }
        if firework_edition == Some(crate::act38side::ORIGINAL)
            && progress.is_some_and(|(id, _, _)| id == act38side::ERATO_PROGRESS)
        {
            refresh_firework_exchange(state)?;
        }
        for path in mirrors {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            state.set_i64(&path, remaining)?;
        }
        let medals =
            crate::medal_progress::record_shop_spend_medals(state, package, now, shop_id, price)?;
        crate::system_push::enqueue_medals(state, medals)?;
        if let (Some(package), Some(activity_id)) = (package, story_shop) {
            crate::system_push::settle_activity_medals(state, package, now, activity_id)?;
        }
        crate::journey_receipts::record(
            state,
            crate::journey_receipts::Receipt {
                at: now,
                kind: "shop".into(),
                subject: format!("{shop_id}/{good_id}"),
                action: format!("兑换 {count} 份 · 消耗 {price}"),
                amounts: vec![("活动代币".into(), coin, remaining)],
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

    fn act12sre_furniture_conversion(
        &self,
        root: &Value,
        package: Option<&Package>,
        furniture: &RewardBundle,
        bought: i64,
        amount: i64,
    ) -> RuleResult<Option<(i64, RewardBundle)>> {
        let history = some_or!(
            root.get(ACT12_ORIGINAL_SHOP_ID).and_then(Value::as_object),
            return Ok(None)
        );
        let groups = self
            .shops
            .get(ACT12_ORIGINAL_SHOP_ID)
            .and_then(|shop| shop.get("shopGroup"))
            .and_then(Value::as_object)
            .or_internal("多索雷斯假日原版商店目录缺失")?;
        let original = groups
            .values()
            .filter_map(|group| group.field_object("shopGood"))
            .flat_map(|goods| goods.iter())
            .find_map(|(good_id, good)| {
                let item = good.get("item")?;
                (item.field_str("id") == Some(furniture.id.as_str())
                    && item.field_str("type") == Some("FURN"))
                .then_some((good_id, item))
            });
        let (good_id, original_item) = some_or!(original, return Ok(None));
        let historical = bought_count(history, good_id)
            .min(i64::from(i32::MAX))
            .max(0)
            * item_bundle(original_item)?.count;
        let rerun_units = bought * furniture.count;
        if historical <= rerun_units {
            return Ok(None);
        }

        let package = package.or_internal("多索雷斯复刻家具兑换需要内容包")?;
        let entries =
            replication_entries(package, "act12sre").or_internal("多索雷斯复刻兑换配置缺失")?;
        let (row, item) = some_or!(
            matching_replication_items(entries, &furniture.id).next(),
            return Ok(None)
        );
        // 兑换表的家具数量是可转换上限，每件单独使用表中对应的情报凭证数量。
        let max_units = item
            .i64("Count")
            .filter(|count| *count > 0)
            .or_internal("多索雷斯复刻家具兑换数量无效")?;
        let converted = (historical.min(max_units) - rerun_units).clamp(0, amount);
        if converted == 0 {
            return Ok(None);
        }
        let token = row
            .table("ReplicateTokenItem")
            .or_internal("多索雷斯复刻情报凭证配置缺失")?;
        let mut tokens =
            replication_voucher(package, token).or_internal("多索雷斯复刻情报凭证配置无效")?;
        tokens.count = tokens
            .count
            .checked_mul(converted)
            .filter(|count| (1..=i64::from(i32::MAX)).contains(count))
            .or_internal("多索雷斯复刻情报凭证配置无效")?;
        Ok(Some((converted, tokens)))
    }
}
