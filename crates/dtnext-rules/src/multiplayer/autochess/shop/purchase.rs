use super::*;

pub(super) struct Purchase {
    pub(super) price: i64,
    pub(super) reward: RewardBundle,
}

impl Ledger {
    pub(super) fn quote(
        &mut self,
        package: &Package,
        shop: &Value,
        now: i64,
        args: &Value,
    ) -> RuleResult<Purchase> {
        let good_id = required_string(args, "goodId")?;
        let count = args
            .field_i64("count")
            .filter(|count| (1..=MAX_COUNT).contains(count))
            .or_bad_request("购买数量必须为正 Int32")?;
        let (group_id, group, good) = catalog::find_good(shop, good_id)?;
        check_group(package, self, shop, group_id, now)?;

        match enum_name(package, good.get("goodType"), GOOD_TYPE)? {
            "NORMAL" => self.normal(package, good_id, good, count),
            "PROGRESS" => self.progress(package, group, good, count),
            _ => Err(RuleError::internal("卫戍商店商品类型不支持")),
        }
    }

    fn normal(
        &mut self,
        package: &Package,
        good_id: &str,
        good: &Value,
        count: i64,
    ) -> RuleResult<Purchase> {
        let bought = self.bought_count(good_id);
        let total = bought
            .checked_add(count)
            .filter(|total| *total <= MAX_COUNT)
            .or_bad_request("商品购买次数溢出")?;
        let limit = good
            .field_i64("availCount")
            .or_internal("卫戍商店限购配置缺失")?;
        RuleError::reject_if(limit > 0 && total > limit, "商品剩余数量不足")?;
        let price = checked_product(configured_price(good)?, count)?;
        let reward = item_reward(package, required_value(good, "item")?, count)?;

        self.record_count(good_id, total);
        Ok(Purchase { price, reward })
    }

    fn progress(
        &mut self,
        package: &Package,
        group: &Value,
        good: &Value,
        count: i64,
    ) -> RuleResult<Purchase> {
        RuleError::reject_if(count != 1, "阶梯商品每次只能购买一档")?;
        let progress_id = required_string(good, "progressGoodId")?;
        let tiers = group
            .get("progressGoods")
            .and_then(|tiers| tiers.get(progress_id))
            .and_then(Value::as_array)
            .filter(|tiers| !tiers.is_empty())
            .or_internal("卫戍商店阶梯配置缺失")?;
        let (order, consumed) = self.progress_state(progress_id)?;
        RuleError::reject_if(consumed != 0, "阶梯商品已售罄")?;
        let mut orders = BTreeSet::new();
        for tier in tiers {
            let order = positive_integer(tier, "order")?;
            RuleError::internal_if(!orders.insert(order), "卫戍商店阶梯序号重复")?;
        }
        let tier = tiers
            .iter()
            .find(|tier| tier.field_i64("order") == Some(order))
            .or_internal("卫戍商店当前阶梯配置缺失")?;
        let next_order = orders
            .range((std::ops::Bound::Excluded(order), std::ops::Bound::Unbounded))
            .next()
            .copied();
        let price = configured_price(tier)?;
        let reward = item_reward(package, required_value(tier, "item")?, 1)?;

        self.advance_tier(progress_id, order, next_order);
        Ok(Purchase { price, reward })
    }
}

pub(super) fn owns_cosmetic(state: &mut PlayerState, reward: &RewardBundle) -> bool {
    let id = reward.id.as_str();
    match reward.item_type.as_str() {
        "CHAR_SKIN" => state.get_i64_or_zero(&["skin", "characterSkins", id]) > 0,
        "PLAYER_AVATAR" => state.contains(&["avatar", "avatar_icon", id]),
        "EMOTICON_SET" => state
            .get(&["emoticon", "unlockTheme"])
            .and_then(|themes| {
                themes
                    .as_array()
                    .map(|themes| themes.iter().any(|theme| theme == id))
            })
            .unwrap_or(false),
        _ => false,
    }
}

fn item_reward(package: &Package, item: &Value, multiplier: i64) -> RuleResult<RewardBundle> {
    Ok(RewardBundle::new(
        required_string(item, "id")?,
        checked_product(positive_integer(item, "count")?, multiplier)?,
        enum_name(package, item.get("type"), ITEM_TYPE_ENUM)?,
    ))
}
