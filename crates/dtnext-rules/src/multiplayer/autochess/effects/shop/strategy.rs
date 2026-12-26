use super::*;

impl EffectState {
    pub(super) fn try_sale_swap(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
    ) -> RuleResult<bool> {
        let Some(buff) = self
            .directive_buffs(context)
            .find(|row| row.key == "sell_char_swap_shop_char")
        else {
            return Ok(false);
        };
        let id = some_or!(argument(args, "instId"), return Ok(false));
        if self.strategy_sale_swaps >= buff.number("count")? {
            return Ok(false);
        }
        let chess = some_or!(economy.swap_sold_character(context, id)?, return Ok(false));
        self.grant_or_defer_character(context, economy, &chess)?;
        self.strategy_sale_swaps += 1;
        Ok(true)
    }

    pub(super) fn after_strategy_acquisition(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        chess: &str,
    ) -> RuleResult {
        for buff in self
            .directive_buffs(context)
            .filter(|row| row.key == "gain_bond_cnt_shop_up_discount")
        {
            let threshold = buff.positive("count")?;
            if self.strategy_upgrade_progress < threshold
                && economy
                    .intrinsic
                    .has_bond(context.season, chess, buff.text("bond")?)
            {
                self.strategy_upgrade_progress += 1;
                if self.strategy_upgrade_progress == threshold {
                    economy.upgrade_price = economy
                        .upgrade_price
                        .saturating_sub(buff.positive("value")?)
                        .max(0);
                }
            }
        }
        Ok(())
    }

    pub(super) fn after_strategy_upgrade(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> RuleResult {
        self.strategy_upgrade_progress = 0;
        for buff in self
            .directive_buffs(context)
            .filter(|row| row.key == "shop_up_bond_refresh_once")
        {
            if buff.matching_numbers("lvlist", |level| level == economy.shop_level)? > 0 {
                let bond = buff.text("bond")?;
                economy.grant_preferential_refresh(context.mode(), bond)?;
            }
        }
        Ok(())
    }

    pub(super) fn after_strategy_purchase(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        good: &ShopGood,
    ) -> RuleResult {
        for buff in self
            .directive_buffs(context)
            .filter(|row| row.key == "buy_bond_char_cnt_gain_equip")
        {
            if good.chess_type != 0
                || !economy
                    .intrinsic
                    .has_bond(context.season, &good.chess_id, buff.text("bond")?)
            {
                continue;
            }
            let threshold = buff.positive("count")?;
            self.strategy_equipment_progress += 1;
            if self.strategy_equipment_progress >= threshold {
                self.strategy_equipment_progress -= threshold;
                for _ in 0..buff.positive("count2")? {
                    let id = some_or!(
                        economy.draw_equipment_up_to(context.season, economy.shop_level)?,
                        break
                    );
                    self.grant_selected_equipment(context.season, economy, &id)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn after_strategy_refresh(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> RuleResult {
        for buff in self
            .directive_buffs(context)
            .filter(|row| row.key == "refresh_shop_count_gain_coin_bond_char_chess")
        {
            let interval = buff.positive("refresh_count")?;
            self.strategy_manual_refreshes = self.strategy_manual_refreshes.saturating_add(1);
            let count = self.strategy_manual_refreshes;
            if count % interval == 0 && count / interval <= buff.positive("max_count")? {
                if buff.parameter("coin").is_some() {
                    economy.grant_coin(buff.number("coin")?)?;
                }
                self.grant_faction_recruits(context, economy, buff.text("bond")?, 1)?;
            }
        }
        Ok(())
    }

    pub(super) fn count_discount_purchase(
        &mut self,
        season: &Value,
        band_id: &str,
        economy: &Economy,
        purchased: &ShopGood,
    ) -> RuleResult {
        let band_id = self.directive_band(season, band_id);
        for buff in band_buffs(season, band_id).filter(|row| row.key == "round_buy_bond_char_price")
        {
            if economy
                .intrinsic
                .has_bond(season, &purchased.chess_id, buff.text("bond")?)
            {
                self.strategy_bond_purchases = self.strategy_bond_purchases.saturating_add(1);
            }
        }
        if purchased.chess_type == 1 {
            self.equipment_discount = 0;
        }
        Ok(())
    }
}
