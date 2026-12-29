use super::*;
use crate::multiplayer::autochess::economy::IntrinsicBonds;

impl EffectState {
    pub(crate) fn settle_shop_bonds(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> RuleResult {
        // 下一次休整操作可能让盟约失活，不能等到开战才记录解锁和蚀刻章所用的峰值。
        if !context.data.is_legacy() {
            economy.record_bond_peaks();
        }
        let season = context.season;
        let band_id = self.directive_band(season, context.band_id);

        self.pay_new_bond_layers(context, economy, band_id)?;
        for good in economy.goods.values_mut() {
            good.price = if good.chess_type == 0 {
                self.character_price(season, band_id, &economy.intrinsic, &good.chess_id)?
            } else {
                let price = integer(&season["trapChessDataDict"][&good.chess_id]["purchasePrice"])?;
                price.saturating_sub(self.equipment_discount).max(0)
            };
        }
        Ok(())
    }

    fn pay_new_bond_layers(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        band_id: &str,
    ) -> RuleResult {
        let season = context.season;
        for (id, status) in economy.bonds.iter().filter(|(_, bond)| bond.is_active) {
            let peak = self.peak_bond_layers.entry(id.clone()).or_default();
            let layers = status.stack_persist_cnt;
            if layers <= *peak {
                continue;
            }
            if id == "visiShip" && !context.data.is_legacy() {
                let effect = bond_effect(season, band_id, id);
                for buff in buffs(season, effect).filter(|row| row.key == "bond_layer_gain_coin") {
                    let interval = buff.positive("layer")?;
                    let crossed = layers / interval - *peak / interval;
                    if crossed > 0 {
                        let reward = crossed.saturating_mul(buff.positive("count")?);
                        economy.coin = add_coin(economy.coin, reward)?;
                    }
                }
            }
            *peak = layers;
        }

        Ok(())
    }

    fn character_price(
        &self,
        season: &Value,
        band_id: &str,
        intrinsic: &IntrinsicBonds,
        chess_id: &str,
    ) -> RuleResult<i32> {
        let original = integer(&character_prices(season, chess_id)?["purchasePrice"])?;
        let mut price = original.saturating_sub(garrison::purchase_discount(season, chess_id)?);
        for buff in band_buffs(season, band_id).filter(|row| row.key == "round_buy_bond_char_price")
        {
            if self.strategy_bond_purchases < buff.number("n")?
                && intrinsic.has_bond(season, chess_id, buff.text("bond")?)
            {
                price = price.min(buff.number("price")?);
            }
        }
        for (id, peak) in &self.peak_bond_layers {
            let effect = bond_effect(season, band_id, id);
            for buff in buffs(season, effect).filter(|row| row.key == "bond_goods_disc_tier2") {
                if !intrinsic.has_bond(season, chess_id, buff.text("bond")?) {
                    continue;
                }
                let thresholds = buff.matching_numbers("layer_list", |layer| *peak >= layer)?;
                price = price.saturating_sub(thresholds.saturating_mul(buff.number("discount")?));
            }
        }

        Ok(price.max(0))
    }
}
