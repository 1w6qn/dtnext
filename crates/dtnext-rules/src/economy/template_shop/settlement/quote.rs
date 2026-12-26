use super::*;

impl<'a> Purchase<'a> {
    pub(super) fn quote(
        &self,
        state: &mut PlayerState,
        listing: &Listing<'a>,
        preview: Option<&mut preview::Quote>,
    ) -> RuleResult<Exchange<'a>> {
        match listing.good.field_str("goodType") {
            Some("PROGRESS") => self.progress_quote(state, listing, preview),
            Some("NORMAL") => self.normal_quote(state, listing, preview),
            _ => Err(RuleError::internal("模板商店商品类型无效")),
        }
    }

    fn progress_quote(
        &self,
        state: &mut PlayerState,
        listing: &Listing<'a>,
        preview: Option<&mut preview::Quote>,
    ) -> RuleResult<Exchange<'a>> {
        let good = listing.good;
        let group = listing.group;
        // 原生阶梯详情每次只购买一档；info 不记录阶梯次数。
        if self.request.count != 1 {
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
        let mut progress = Progress::for_purchase(&listing.entry, progress_id)?;
        if progress.count != 0 {
            if let (1, Some(view)) = (progress.count, preview) {
                view.status = "已兑完";
                view.redeemed = Some(tiers.len() as i64);
                view.limit = view.redeemed;
            }
            return Err(purchase_rejected());
        }
        if self.firework_edition == Some(crate::act38side::ORIGINAL)
            && progress_id == act38side::ERATO_PROGRESS
        {
            progress.order = progress.order.max(act38side::erato_order(state));
        }
        let mut by_order = std::collections::BTreeMap::new();
        for tier in tiers {
            let order = tier
                .field_i64("order")
                .filter(|order| (1..=i64::from(i32::MAX)).contains(order))
                .or_internal("模板商店阶梯顺序无效")?;
            RuleError::internal_if(by_order.insert(order, tier).is_some(), "模板商店阶梯顺序重复")?;
        }
        let order = progress.order;
        let tier = by_order.get(&order).ok_or_else(purchase_rejected)?;
        let next = by_order.range((order + 1)..).next().map(|(&order, _)| order);
        let price = configured_price(tier)?;
        if let Some(view) = preview {
            view.redeemed = Some(by_order.range(..order).count() as i64);
            view.limit = Some(by_order.len() as i64);
            view.item = tier["item"]["id"].as_str().map(str::to_owned);
            view.units = tier["item"]["count"].as_i64();
        }
        let reward = item_bundle(tier.get("item").or_internal("模板商店阶梯奖励缺失")?)?;
        Ok(Exchange {
            price,
            stock: Stock::Progress { id: progress_id, next: progress.advance(next) },
            rewards: vec![reward],
        })
    }

    fn normal_quote(
        &self,
        state: &mut PlayerState,
        listing: &Listing<'a>,
        mut preview: Option<&mut preview::Quote>,
    ) -> RuleResult<Exchange<'a>> {
        let good = listing.good;
        let count = self.request.count;
        let bought = bought_count(&listing.entry, &self.request.good_id);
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
        let owned_skin = skin && crate::shop_buy::owns_skin(state, &reward.id);
        let vouchers = if owned_skin {
            self.package.zip(self.edition).and_then(|(pkg, id)| {
                dtnext_rules_core::reward::positive_replication_exchange(pkg, id, &reward.id)
            }).and_then(|(limit, amount)| (limit == 1).then_some(amount))
        } else {
            None
        };
        if self.mainss_rewards.as_ref().is_some_and(|shop| shop.owned(state, &reward))
            || skin && (count != 1 || owned_skin && vouchers.is_none())
        {
            if let Some(view) = preview {
                view.status = "已经拥有";
            }
            return Err(purchase_rejected());
        }
        if let Some(view) = preview {
            let bound = i64::from(i32::MAX);
            let cap = if avail > 0 { avail.min(bound) } else { bound };
            view.maximum = if skin {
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
        let mut rewards = Vec::new();
        if let Some(tokens) = vouchers {
            rewards.push(RewardBundle::new("REP_COIN", tokens, "REP_COIN"));
        } else {
            let converted = if self.request.shop_id == ACT12_RERUN_SHOP_ID && reward.item_type == "FURN" {
                self.act12sre_furniture_conversion(state, &reward, bought, amount)?
            } else {
                None
            };
            reward.count = amount;
            if let Some((quantity, tokens)) = converted {
                reward.count -= quantity;
                rewards.push(tokens);
            }
            if reward.count > 0 {
                rewards.push(reward);
            }
        }
        Ok(Exchange { price, stock: Stock::Normal { total }, rewards })
    }
}
