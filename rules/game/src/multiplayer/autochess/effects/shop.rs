mod consumable;
mod pricing;
mod rewards;
mod strategy;

use super::super::economy::{
    normal_id, price_by_tier, sample_special_offers, CharacterMerge, Economy, ShopGood,
};
use super::super::equipment_stock::EquipmentStock;
use super::super::AutoChessData;
use super::{
    add_coin, band_buffs, bond_effect, buffs, garrison, Buff, EffectState, COIN_JAR_EFFECT,
    MAX_COIN,
};
use dtnext_rules_core::prelude::*;
use rand::{rngs::StdRng, Rng, SeedableRng};

use super::super::market::garrison as garrison_pools;

pub(crate) struct EffectContext<'a> {
    pub data: &'a AutoChessData,
    pub season: &'a Value,
    pub mode_id: &'a str,
    pub squad: &'a Value,
    pub band_id: &'a str,
    pub round: u8,
}

impl<'a> EffectContext<'a> {
    pub(in crate::multiplayer::autochess) fn mode(&self) -> &'a Value {
        &self.season["modeDataDict"][self.mode_id]
    }

    pub(super) fn tier_rewards(&self, economy: &Economy, tier: i32) -> RuleResult<Vec<ShopGood>> {
        let mut pool = economy.reward_candidates(self, tier)?;
        pool.retain(|good| character_tier(self.season, &good.chess_id).ok() == Some(tier));
        Ok(pool)
    }

    pub(super) fn bond_rewards(
        &self,
        economy: &Economy,
        tier: i32,
        bond: &str,
    ) -> RuleResult<Vec<ShopGood>> {
        let mut pool = economy.reward_candidates(self, tier)?;
        pool.retain(|good| {
            economy
                .intrinsic
                .has_bond(self.season, &good.chess_id, bond)
        });
        Ok(pool)
    }
}

impl EffectState {
    fn directive_buffs<'a>(
        &self,
        context: &EffectContext<'a>,
    ) -> impl Iterator<Item = super::Buff<'a>> {
        band_buffs(
            context.season,
            self.directive_band(context.season, context.band_id),
        )
    }

    pub(crate) fn operate_economy(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        action: &str,
        args: &Value,
    ) -> RuleResult<Option<CharacterMerge>> {
        self.operate_economy_with_beacon(context, economy, action, args, false)
    }

    pub(in crate::multiplayer::autochess) fn is_beacon(season: &Value, chess_id: &str) -> bool {
        season["trapChessDataDict"][chess_id]["effectId"]
            .as_str()
            .is_some_and(|id| buffs(season, id).any(|effect| effect.key == "equip_tier_recr_gift"))
    }

    pub(in crate::multiplayer::autochess) fn use_team_beacon(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
    ) -> RuleResult {
        self.operate_economy_with_beacon(context, economy, "useEquip", args, true)?;
        Ok(())
    }

    fn operate_economy_with_beacon(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        action: &str,
        args: &Value,
        team_beacon: bool,
    ) -> RuleResult<Option<CharacterMerge>> {
        let mut next = economy.clone();
        let mut effects = self.clone();
        effects.settle_shop_bonds(context, &mut next)?;
        // 先结算盟约收入，避免把这笔收入抵扣到本次消费统计。
        let balance_before_action = next.coin;
        let purchased = match action {
            "shopBuy" => purchased_good(&next, args).cloned(),
            _ => None,
        };
        let selling_character = action == "destroyChess" && args["chessType"].as_i64() == Some(0);
        let swapped = selling_character && effects.try_sale_swap(context, &mut next, args)?;
        let merge = if !swapped
            && (action != "useEquip"
                || !effects.use_consumable(context, &mut next, args, team_beacon)?)
        {
            next.apply_to_candidate(context, action, args)?
        } else {
            None
        };

        if matches!(action, "shopBuy" | "shopRefresh" | "shopUpgrade") {
            effects.round_coin_cost = effects
                .round_coin_cost
                .saturating_add(balance_before_action.saturating_sub(next.coin).max(0));
        }
        if action == "shopUpgrade" {
            effects.after_strategy_upgrade(context, &mut next)?;
        }
        if action == "shopRefresh" {
            effects.after_shop_refresh(
                context.season,
                context.band_id,
                context.round,
                &mut next,
            )?;
            effects.after_strategy_refresh(context, &mut next)?;
        }
        if let Some(purchased) = &purchased {
            effects.after_shop_purchase(context, &next, purchased)?;
            if args["isSpecial"] != true {
                effects.count_discount_purchase(
                    context.season,
                    context.band_id,
                    &next,
                    purchased,
                )?;
                effects.after_strategy_purchase(context, &mut next, purchased)?;
            }
        }
        if selling_character && !swapped {
            if let Some(unit) = argument(args, "instId").and_then(|id| economy.characters.get(&id))
            {
                garrison::on_sale(context, unit, &mut next, &mut effects)?;
            }
        }
        self.commit_shop(context, economy, effects, next, true)?;
        Ok(merge)
    }

    pub(super) fn commit_shop(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        mut effects: Self,
        mut next: Economy,
        resolve_reserves: bool,
    ) -> RuleResult {
        if resolve_reserves {
            effects.retry_reward_characters(context, &mut next)?;
            effects.retain_character_targets(&next);
            effects.on_new_characters(context, economy, &mut next)?;
            effects.retry_reward_equipment(context.season, &mut next)?;
            next.refresh_item_bonds(context)?;
        }
        effects.settle_shop_bonds(context, &mut next)?;
        *economy = next;
        *self = effects;
        Ok(())
    }

    pub(crate) fn round_coin_cost(&self) -> i32 {
        self.round_coin_cost
    }

    pub(super) fn on_new_characters(
        &mut self,
        context: &EffectContext<'_>,
        before: &Economy,
        after: &mut Economy,
    ) -> RuleResult {
        let gained: Vec<_> = after
            .characters
            .values()
            .filter(|row| !before.characters.contains_key(&row.inst_id))
            .cloned()
            .collect();
        self.round_gained_characters = self
            .round_gained_characters
            .saturating_add(i32::try_from(gained.len()).unwrap_or(i32::MAX));
        for unit in gained {
            self.after_strategy_acquisition(context, after, &unit.chess_id)?;
            garrison::on_gain(context, &unit, after, self)?;
        }
        Ok(())
    }
}

pub(super) fn character_prices<'a>(season: &'a Value, chess_id: &str) -> RuleResult<&'a Value> {
    price_by_tier(season, chess_id, character_tier(season, chess_id)?)
}

pub(super) fn character_tier(season: &Value, chess_id: &str) -> RuleResult<i32> {
    let normal = normal_id(season, chess_id);
    integer(&season["charShopChessDatas"][normal]["chessLevel"])
}

pub(super) fn reward_tier(pool: &str) -> Option<i32> {
    pool.strip_prefix("pool_chess_shop_")
        .and_then(|name| name.strip_suffix("_reward"))
        .and_then(|number| number.parse::<i32>().ok())
        .filter(|tier| (1..=6).contains(tier))
}

fn integer(value: &Value) -> RuleResult<i32> {
    value
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .or_internal("卫戍协议调度价格或等阶无效")
}

fn argument(args: &Value, key: &str) -> Option<i32> {
    args[key]
        .as_i64()
        .and_then(|value| i32::try_from(value).ok())
}

fn purchased_good<'a>(economy: &'a Economy, args: &Value) -> Option<&'a ShopGood> {
    let slot = argument(args, "slotId")?;
    if args["isSpecial"] == true {
        economy.special_goods.get(&slot)
    } else {
        economy.goods.get(&slot)
    }
}
