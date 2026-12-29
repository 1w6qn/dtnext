use super::*;

impl Shelf<'_, '_> {
    pub(super) fn price_goods(
        &self,
        specs: &[(String, i64)],
        sale_slot: Option<usize>,
        gold_id: &str,
    ) -> RuleResult<Vec<Value>> {
        specs
            .iter()
            .enumerate()
            .map(|(index, (id, cost))| {
                self.price_good(index, id, *cost, sale_slot == Some(index), gold_id)
            })
            .collect()
    }

    fn price_good(
        &self,
        index: usize,
        item_id: &str,
        cost: i64,
        sale: bool,
        gold_id: &str,
    ) -> RuleResult<Value> {
        let Self {
            merchant,
            pkg,
            current,
            theme,
            rules,
            detail,
            half,
            ..
        } = *self;
        let tiered = merchant.graded_collection;
        let item_id = if item_id.contains("_recruit_ticket_") {
            crate::rlv2::battle_reward::recruit_ticket_variant(pkg, current, theme, item_id, "shop")
        } else {
            item_id.to_owned()
        };
        let base = if merchant.grid_merchant && item_id == rogue_6_effects::SANDBOX_BETA {
            cost
        } else if merchant.copper_extensions && item_id == "rogue_5_relic_legacy_12" {
            // 界园按 PRTS《珍玩集册》026 的热水壶特价，单品页仍列通用价 8 锭。
            1
        } else if merchant.rarity_price
            && (item_id.contains("_relic_") || item_id.contains("_totem_"))
        {
            let rarity = detail
                .dict_record("Items", &item_id)
                .and_then(|row| row.enum_value("Rarity"))
                .or_internal("商店物品稀有度缺失")?;
            if (2..=4).contains(&rarity) {
                rules.rarity_price_step * rarity
            } else {
                cost
            }
        } else if merchant.double_ticket_price && item_id.contains("_recruit_ticket_double_") {
            rules.double_ticket_price
        } else if merchant.temporary_ticket == Some(item_id.as_str()) {
            rules.rogue_4_temp_ticket_price
        } else {
            cost
        };
        let ratio: f64 = if half { rules.sale_ratio } else { 1.0 };
        let price = if tiered {
            research_offer_price(pkg, detail, current, &item_id, base, half || sale)
        } else {
            (base as f64 * ratio).ceil() as i64
        };
        let display = price != base;
        let retain = if sale || (half && !(merchant.individual_regions || tiered)) {
            json!(rules.sale_ratio)
        } else {
            json!(1)
        };
        Ok(json!({
            "index": index.to_string(),
            "itemId": content::effective_relic_id(pkg, current, &item_id),
            "count": 1,
            "priceId": gold_id,
            "priceCount": price,
            "origCost": base,
            "displayPriceChg": display,
            "_retainDiscount": retain,
        }))
    }
}
