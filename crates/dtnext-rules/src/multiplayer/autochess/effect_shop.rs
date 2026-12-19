use rand::{rngs::StdRng, Rng, SeedableRng};
use serde_json::{json, Value};

use super::super::economy::{
    CharacterMerge, Economy, ShopGood, CHARACTER_RESERVE_FULL, EQUIPMENT_RESERVE_FULL,
};
use super::super::equipment_stock::EquipmentStock;
use super::super::AutoChessData;
use super::{add_coin, band_buffs, bond_effect, buffs, garrison, EffectState, COIN_JAR_EFFECT};
use crate::RuleError;

#[path = "garrison_pools.rs"]
mod garrison_pools;

pub(crate) struct EffectContext<'a> {
    pub data: &'a AutoChessData,
    pub season: &'a Value,
    pub mode_id: &'a str,
    pub squad: &'a Value,
    pub band_id: &'a str,
    pub round: u8,
}

impl EffectState {
    fn directive_buffs<'a>(&self, context: &EffectContext<'a>) -> impl Iterator<Item = super::Buff<'a>> {
        band_buffs(context.season, self.directive_band(context.season, context.band_id))
    }

    pub(crate) fn operate_economy(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        action: &str,
        args: &Value,
    ) -> Result<Option<CharacterMerge>, RuleError> {
        self.operate_economy_with_beacon(context, economy, action, args, false)
    }

    pub(in crate::multiplayer::autochess) fn is_beacon(season: &Value, chess_id: &str) -> bool {
        season["trapChessDataDict"][chess_id]["effectId"].as_str().is_some_and(|id| {
            buffs(season, id).any(|effect| effect.key == "equip_tier_recr_gift")
        })
    }

    pub(in crate::multiplayer::autochess) fn use_team_beacon(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
    ) -> Result<(), RuleError> {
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
    ) -> Result<Option<CharacterMerge>, RuleError> {
        let mut next = economy.clone();
        let mut effects = self.clone();
        effects.settle_shop_bonds(context, &mut next)?;
        // A pending bond payout is income, not a discount on this operation.
        let balance_before_action = next.coin;
        let purchased = match action {
            "shopBuy" => purchased_good(&next, args).cloned(),
            _ => None,
        };
        let swapped = action == "destroyChess"
            && args["chessType"].as_i64() == Some(0)
            && effects.try_sale_swap(context, &mut next, args)?;
        let merge = if !swapped
            && (action != "useEquip" || !effects.use_consumable(context, &mut next, args, team_beacon)?)
        {
            next.apply(
                context.data,
                context.season,
                context.mode_id,
                context.squad,
                action,
                args,
            )?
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
                effects.count_discount_purchase(context.season, context.band_id, &next, purchased)?;
                effects.after_strategy_purchase(context, &mut next, purchased)?;
            }
        }
        if !swapped && action == "destroyChess" && args["chessType"].as_i64() == Some(0) {
            if let Some(unit) = argument(args, "instId").and_then(|id| economy.characters.get(&id))
            {
                garrison::on_sale(context, unit, &mut next, &mut effects)?;
            }
        }
        effects.resolve_reserve_rewards(context, economy, &mut next)?;
        effects.settle_shop_bonds(context, &mut next)?;
        *economy = next;
        *self = effects;
        Ok(merge)
    }

    pub(super) fn resolve_reserve_rewards(
        &mut self,
        context: &EffectContext<'_>,
        before: &Economy,
        after: &mut Economy,
    ) -> Result<(), RuleError> {
        self.retry_reward_characters(context, after)?;
        self.retain_character_targets(after);
        self.on_new_characters(context, before, after)?;
        self.retry_reward_equipment(context.season, after)?;
        after.refresh_item_bonds(context)
    }

    pub(crate) fn settle_shop_bonds(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        // 下一次休整操作可能让盟约失活，不能等到开战才记录解锁和蚀刻章所用的峰值。
        if !context.data.is_legacy() {
            economy.record_bond_peaks();
        }
        let season = context.season;
        let band_id = self.directive_band(season, context.band_id);
        for (id, status) in economy.bonds.iter().filter(|(_, bond)| bond.is_active) {
            let peak = self.peak_bond_layers.entry(id.clone()).or_default();
            let layers = status.stack_persist_cnt;
            if layers <= *peak {
                continue;
            }
            if id == "visiShip" && !context.data.is_legacy() {
                let effect = bond_effect(season, band_id, id);
                for buff in buffs(season, effect).filter(|row| row.key == "bond_layer_gain_coin") {
                    let interval = positive(&buff, "layer")?;
                    let crossed = layers / interval - *peak / interval;
                    if crossed > 0 {
                        let reward = crossed.saturating_mul(positive(&buff, "count")?);
                        economy.coin = add_coin(economy.coin, reward)?;
                    }
                }
            }
            *peak = layers;
        }
        for good in economy.goods.values_mut() {
            if good.chess_type == 0 {
                let original =
                    integer(&character_prices(season, &good.chess_id)?["purchasePrice"])?;
                let mut price =
                    original.saturating_sub(garrison::purchase_discount(season, &good.chess_id)?);
                for buff in
                    band_buffs(season, band_id).filter(|row| row.key == "round_buy_bond_char_price")
                {
                    if self.strategy_bond_purchases < buff.number("n")?
                        && economy.intrinsic.has_bond(season, &good.chess_id, buff.text("bond")?)
                    {
                        price = price.min(buff.number("price")?);
                    }
                }
                for (id, peak) in &self.peak_bond_layers {
                    let effect = bond_effect(season, band_id, id);
                    for buff in
                        buffs(season, effect).filter(|row| row.key == "bond_goods_disc_tier2")
                    {
                        if !economy.intrinsic.has_bond(season, &good.chess_id, buff.text("bond")?) {
                            continue;
                        }
                        let mut thresholds = 0_i32;
                        for layer in buff.text("layer_list")?.split(',') {
                            let required = layer
                                .parse::<i32>()
                                .map_err(|_| buff.invalid_parameter("layer_list"))?;
                            thresholds += i32::from(*peak >= required);
                        }
                        price = price
                            .saturating_sub(thresholds.saturating_mul(buff.number("discount")?));
                    }
                }
                good.price = price.max(0);
            } else {
                let price = integer(&season["trapChessDataDict"][&good.chess_id]["purchasePrice"])?;
                good.price = price.saturating_sub(self.equipment_discount).max(0);
            }
        }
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
    ) -> Result<(), RuleError> {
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

    fn try_sale_swap(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
    ) -> Result<bool, RuleError> {
        let Some(buff) = self.directive_buffs(context)
            .find(|row| row.key == "sell_char_swap_shop_char")
        else {
            return Ok(false);
        };
        let Some(id) = argument(args, "instId") else {
            return Ok(false);
        };
        if self.strategy_sale_swaps >= buff.number("count")? {
            return Ok(false);
        }
        let Some(chess) = economy.swap_sold_character(
            context.data,
            context.season,
            context.mode_id,
            context.squad,
            id,
        )?
        else {
            return Ok(false);
        };
        self.grant_or_defer_character(context, economy, &chess)?;
        self.strategy_sale_swaps += 1;
        Ok(true)
    }

    fn after_strategy_acquisition(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        chess: &str,
    ) -> Result<(), RuleError> {
        for buff in self.directive_buffs(context)
            .filter(|row| row.key == "gain_bond_cnt_shop_up_discount")
        {
            let threshold = positive(&buff, "count")?;
            if self.strategy_upgrade_progress < threshold
                && economy.intrinsic.has_bond(context.season, chess, buff.text("bond")?)
            {
                self.strategy_upgrade_progress += 1;
                if self.strategy_upgrade_progress == threshold {
                    economy.upgrade_price = economy
                        .upgrade_price
                        .saturating_sub(positive(&buff, "value")?)
                        .max(0);
                }
            }
        }
        Ok(())
    }

    fn after_strategy_upgrade(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        self.strategy_upgrade_progress = 0;
        for buff in self.directive_buffs(context)
            .filter(|row| row.key == "shop_up_bond_refresh_once")
        {
            let mut matched = false;
            for level in buff.text("lvlist")?.split(',') {
                matched |= level
                    .parse::<i32>()
                    .map_err(|_| buff.invalid_parameter("lvlist"))?
                    == economy.shop_level;
            }
            if matched {
                let bond = buff.text("bond")?;
                economy.grant_preferential_refresh(&context.season["modeDataDict"][context.mode_id], bond)?;
            }
        }
        Ok(())
    }

    fn after_strategy_purchase(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        good: &ShopGood,
    ) -> Result<(), RuleError> {
        for buff in self.directive_buffs(context)
            .filter(|row| row.key == "buy_bond_char_cnt_gain_equip")
        {
            if good.chess_type != 0 || !economy.intrinsic.has_bond(context.season, &good.chess_id, buff.text("bond")?)
            {
                continue;
            }
            let threshold = positive(&buff, "count")?;
            self.strategy_equipment_progress += 1;
            if self.strategy_equipment_progress >= threshold {
                self.strategy_equipment_progress -= threshold;
                for _ in 0..positive(&buff, "count2")? {
                    let Some(id) = economy.draw_equipment_up_to(context.season, economy.shop_level)? else {
                        break;
                    };
                    self.grant_selected_equipment(context.season, economy, &id)?;
                }
            }
        }
        Ok(())
    }

    fn after_strategy_refresh(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        for buff in self.directive_buffs(context)
            .filter(|row| row.key == "refresh_shop_count_gain_coin_bond_char_chess")
        {
            let interval = positive(&buff, "refresh_count")?;
            self.strategy_manual_refreshes = self.strategy_manual_refreshes.saturating_add(1);
            let count = self.strategy_manual_refreshes;
            if count % interval == 0 && count / interval <= positive(&buff, "max_count")? {
                if buff.parameter("coin").is_some() {
                    economy.grant_coin(buff.number("coin")?)?;
                }
                self.grant_faction_recruits(context, economy, buff.text("bond")?, 1)?;
            }
        }
        Ok(())
    }

    pub(super) fn grant_round_recruits(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        for buff in self.directive_buffs(context)
            .filter(|row| row.key == "gain_bond_char_per_round")
        {
            let elapsed = i32::from(context.round) - positive(&buff, "round")?;
            if elapsed >= 0 && elapsed % positive(&buff, "preround")? == 0 {
                self.grant_faction_recruits(
                    context,
                    economy,
                    buff.text("bond")?,
                    positive(&buff, "count")?,
                )?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn grant_reinforcements(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        bond: &str,
        count: i32,
    ) -> Result<(), RuleError> {
        let mut next = economy.clone();
        let mut effects = self.clone();
        effects.grant_faction_recruits(context, &mut next, bond, count)?;
        effects.resolve_reserve_rewards(context, economy, &mut next)?;
        effects.settle_shop_bonds(context, &mut next)?;
        *economy = next;
        *self = effects;
        Ok(())
    }

    fn grant_faction_recruits(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        bond: &str,
        count: i32,
    ) -> Result<(), RuleError> {
        let mut pool = economy.reward_candidates(context, economy.shop_level)?;
        pool.retain(|good| economy.intrinsic.has_bond(context.season, &good.chess_id, bond));
        self.grant_random_recruits(context, economy, &pool, count)
    }

    pub(super) fn grant_random_recruits(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        pool: &[ShopGood],
        count: i32,
    ) -> Result<(), RuleError> {
        for _ in 0..count {
            let Some(id) = economy.draw_reward_character(context, pool)? else {
                break;
            };
            self.grant_or_defer_character(context, economy, &id)?;
        }
        Ok(())
    }

    pub(super) fn grant_fixed_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        chess_id: &str,
    ) -> Result<(), RuleError> {
        if !economy.equipment_available(season, chess_id) {
            return Ok(());
        }
        self.grant_selected_equipment(season, economy, chess_id)
    }

    pub(in super::super) fn grant_selected_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        chess_id: &str,
    ) -> Result<(), RuleError> {
        match economy.receive_selected_equipment(season, chess_id, 0) {
            Err(RuleError::BadRequest(message)) if message == EQUIPMENT_RESERVE_FULL => {
                economy.reserve_equipment_reward(chess_id);
                self.overflow_rewards.push(chess_id.to_owned());
                Ok(())
            }
            outcome => outcome,
        }
    }

    pub(in super::super) fn count_deferred_equipment(&self, used: &mut EquipmentStock) {
        for chess_id in &self.overflow_rewards {
            used.include(chess_id);
        }
    }

    pub(super) fn grant_equipment_pool(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        pool_id: &str,
        count: u8,
    ) -> Result<(), RuleError> {
        let (common, rare) = garrison_pools::equipment_cards(season, pool_id)?;
        for _ in 0..count {
            let pools = if !rare.is_empty() && economy.sample(garrison_pools::RARE_ODDS) == Some(0) {
                [&rare, &common]
            } else {
                [&common, &rare]
            };
            let selected = pools.into_iter().filter(|pool| !pool.is_empty()).find_map(|pool| {
                economy.sample_equipment(season, pool.iter().copied(), false).map(|index| pool[index])
            });
            let Some(chess_id) = selected else {
                break;
            };
            self.grant_selected_equipment(season, economy, chess_id)?;
        }
        Ok(())
    }

    pub(super) fn grant_character_pool(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        pool_id: &str,
        count: u8,
    ) -> Result<(), RuleError> {
        let members = garrison_pools::character_members(pool_id)?;
        let mut pool = economy.reward_candidates(context, 6)?;
        pool.retain(|good| {
            context.season["charShopChessDatas"][&good.chess_id]["charId"]
                .as_str()
                .is_some_and(|id| members.contains(&id))
        });
        self.grant_random_recruits(context, economy, &pool, i32::from(count))
    }

    pub(super) fn grant_highest_population(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        source: i32,
        excluded: Option<&str>,
    ) -> Result<(), RuleError> {
        let population = economy
            .bonds
            .values()
            .map(|bond| bond.char_cnt)
            .max()
            .unwrap_or(0);
        if population <= 0 {
            return Ok(());
        }
        let mut factions: Vec<_> = economy
            .bonds
            .iter()
            .filter(|(_, bond)| bond.char_cnt == population)
            .collect();
        // The season describes the maximum only. Use identifier order for ties.
        factions.sort_by_key(|(_, bond)| bond.bond_identifier);
        let pool = economy.reward_candidates(context, economy.shop_level)?;
        let omitted = excluded.map(|id| {
            context.season["chessNormalIdLookupDict"][id]
                .as_str()
                .unwrap_or(id)
        });
        for (id, _) in factions {
            let available: Vec<_> = pool
                .iter()
                .filter(|good| {
                    Some(good.chess_id.as_str()) != omitted
                        && economy.intrinsic.has_bond(context.season, &good.chess_id, id)
                })
                .collect();
            if available.is_empty() {
                continue;
            }
            let index = self
                .reward_rng(context.round, source)
                .gen_range(0..available.len());
            return self.grant_or_defer_character(context, economy, &available[index].chess_id);
        }
        Ok(())
    }

    pub(super) fn queue_sale_recruit(
        &self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        tier: i32,
        source: i32,
    ) -> Result<(), RuleError> {
        let mut pool = economy.reward_candidates(context, tier)?;
        pool.retain(|option| {
            character_tier(context.season, &option.chess_id).ok() == Some(tier)
        });
        let mut rng = self.reward_rng(context.round, source);
        let mut offers = std::collections::BTreeMap::new();
        for slot in 0..3 {
            if pool.is_empty() {
                break;
            }
            let mut offer = pool.swap_remove(rng.gen_range(0..pool.len()));
            offer.slot_id = slot;
            offer.price = 0;
            offers.insert(slot, offer);
        }
        economy.enqueue_special_goods(offers);
        Ok(())
    }

    pub(in crate::multiplayer::autochess) fn receive_team_beacon(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        chess_id: &str,
    ) -> Result<bool, RuleError> {
        let mut next = economy.clone();
        if !next.try_grant_character(
            context.data, context.season, context.mode_id, context.squad, chess_id,
        )? {
            return Ok(false);
        }
        let mut effects = self.clone();
        effects.resolve_reserve_rewards(context, economy, &mut next)?;
        effects.settle_shop_bonds(context, &mut next)?;
        *economy = next;
        *self = effects;
        Ok(true)
    }

    pub(super) fn grant_or_defer_character(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        chess_id: &str,
    ) -> Result<(), RuleError> {
        match economy.grant_character(
            context.data,
            context.season,
            context.mode_id,
            context.squad,
            chess_id,
        ) {
            Err(RuleError::BadRequest(message)) if message == CHARACTER_RESERVE_FULL => {
                economy.overflow_character_rewards.push_back(chess_id.to_owned());
                Ok(())
            }
            result => result,
        }
    }

    fn reward_rng(&self, round: u8, source: i32) -> StdRng {
        StdRng::seed_from_u64(
            (u64::from(self.seed as u32) << 32)
                ^ (u64::from(round) << 24)
                ^ u64::from(source as u32),
        )
    }

    pub(super) fn retry_reward_characters(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        // 每次只释放当前这一份，其他待领干员仍占库存，满仓重排的项留到下次。
        for _ in 0..economy.overflow_character_rewards.len() {
            let Some(id) = economy.overflow_character_rewards.pop_front() else { break };
            self.grant_or_defer_character(context, economy, &id)?;
        }
        Ok(())
    }

    pub(super) fn retry_reward_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        for id in std::mem::take(&mut self.overflow_rewards) {
            // 待领份额转入装备区，即使其他席位买入旧货架商品导致超额，也无需再抽库存。
            economy.release_equipment_reward(&id);
            self.grant_selected_equipment(season, economy, &id)?;
        }
        Ok(())
    }

    fn count_discount_purchase(
        &mut self,
        season: &Value,
        band_id: &str,
        economy: &Economy,
        purchased: &ShopGood,
    ) -> Result<(), RuleError> {
        let band_id = self.directive_band(season, band_id);
        for buff in band_buffs(season, band_id).filter(|row| row.key == "round_buy_bond_char_price")
        {
            if economy.intrinsic.has_bond(season, &purchased.chess_id, buff.text("bond")?) {
                self.strategy_bond_purchases = self.strategy_bond_purchases.saturating_add(1);
            }
        }
        if purchased.chess_type == 1 {
            self.equipment_discount = 0;
        }
        Ok(())
    }

    fn use_consumable(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
        team_beacon: bool,
    ) -> Result<bool, RuleError> {
        let Some(inst_id) = argument(args, "equipChessInstId") else {
            return Ok(false);
        };
        let Some(item) = economy.equipment.get(&inst_id) else {
            return Ok(false);
        };
        let item_effect = context.season["trapChessDataDict"][&item.chess_id]["effectId"]
            .as_str()
            .unwrap_or("");
        let regulation = !context.data.is_legacy();
        let Some(effect) = buffs(context.season, item_effect).find(|row| {
            matches!(
                row.key,
                "equip_destory_gain_random_coin" | "gain_coin_when_round_start" | "use_equip_bond_layer"
            ) || regulation && matches!(
                row.key,
                COIN_JAR_EFFECT
                    | "use_equip_next_gold"
                    | "use_equip_take_shop"
                    | "equip_destory_first_bond_char"
                    | "use_equip_reward_same_tier"
                    | "use_equip_upgrade_char"
                    | "use_equip_spe_goods_first_bond"
                    | "use_equip_spe_goods_equip"
                    | "equip_use_main_bond"
                    | "equip_use_deploy"
                    | "equip_destory_skill_pool"
                    | "equip_tier_recr_gift"
            )
        }) else {
            return Ok(false);
        };
        let unit = argument(args, "charChessInstId")
            .and_then(|id| economy.characters.get(&id))
            .ok_or_else(|| RuleError::bad_request("卫戍协议干员实例不存在"))?;
        let target_inst = unit.inst_id;
        let held_rounds = item.coin_jar_rounds;
        let target_chess = unit.chess_id.clone();
        let mut target_bonds = economy.intrinsic.ids(context.season, &target_chess);

        // Consumables are destroyed instead of occupying or replacing an equipment slot.
        economy.apply(
            context.data,
            context.season,
            context.mode_id,
            context.squad,
            "destroyChess",
            &json!({"instId": inst_id, "chessType": 1}),
        )?;
        match effect.key {
            COIN_JAR_EFFECT => {
                let value = effect.number("value")?;
                let interval = effect.number("n")?;
                let delta = effect.number("delta")?;
                if value < 0 {
                    return Err(effect.invalid_parameter("value"));
                }
                if interval <= 0 {
                    return Err(effect.invalid_parameter("n"));
                }
                if delta < 0 {
                    return Err(effect.invalid_parameter("delta"));
                }
                let payout = (i32::from(held_rounds) / interval)
                    .saturating_mul(delta)
                    .saturating_add(value)
                    .min(super::MAX_COIN);
                economy.coin = add_coin(economy.coin, payout)?;
            }
            "equip_destory_gain_random_coin" => {
                let min = effect.number("min")?;
                let max = effect.number("max")?;
                if min < 0 || max < min {
                    return Err(effect.invalid_parameter("max"));
                }
                let seed = (u64::from(self.seed as u32) << 32) | u64::from(inst_id as u32);
                let reward = StdRng::seed_from_u64(seed).gen_range(min..=max);
                economy.coin = add_coin(economy.coin, reward)?;
            }
            "gain_coin_when_round_start" => {
                self.next_round_income_bonus =
                    add_coin(self.next_round_income_bonus, effect.number("count")?)?;
            }
            "use_equip_next_gold" => self.credit_next_round(effect.number("count")?)?,
            "use_equip_take_shop" => {
                let mut slots: Vec<_> = economy.goods.iter()
                    .filter_map(|(&slot, good)| (good.chess_type == 0).then_some(slot))
                    .collect();
                let count = consumable_count(&effect)?;
                if slots.len() < count {
                    return Err(RuleError::bad_request("卫戍协议调度中心的干员不足"));
                }
                for _ in 0..count {
                    let pick = economy.sample(slots.len()).expect("validated shop count");
                    let slot = slots.swap_remove(pick);
                    let good = economy.goods.remove(&slot).expect("sampled existing shop slot");
                    economy.grant_character(context.data, context.season, context.mode_id, context.squad, &good.chess_id)?;
                }
            }
            "equip_destory_first_bond_char" | "use_equip_reward_same_tier" => {
                let normal = context.season["chessNormalIdLookupDict"][&target_chess]
                    .as_str().unwrap_or(&target_chess);
                let same_tier = effect.key == "use_equip_reward_same_tier";
                let owned = economy.characters.values().filter(|u| u.chess_id == normal).count();
                let choices = if same_tier && owned >= 2 {
                    vec![normal.to_owned()]
                } else {
                    let first_bond = target_bonds.next();
                    let tier = if same_tier { character_tier(context.season, normal)? } else { 6 };
                    let mut candidates = economy.reward_candidates(context, tier)?;
                    if same_tier {
                        candidates.retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier));
                    } else {
                        let bond = first_bond.ok_or_else(|| RuleError::bad_request("卫戍协议目标干员没有第一盟约"))?;
                        candidates.retain(|good| economy.intrinsic.has_bond(context.season, &good.chess_id, bond));
                    }
                    let count = if same_tier { 1 } else { consumable_count(&effect)? };
                    if candidates.len() < count {
                        return Err(RuleError::bad_request("卫戍协议道具的可用招募候选不足"));
                    }
                    let mut choices = Vec::with_capacity(count);
                    for _ in 0..count {
                        let pick = economy.sample(candidates.len()).expect("validated candidate count");
                        choices.push(candidates.swap_remove(pick).chess_id);
                    }
                    choices
                };
                for chess_id in choices {
                    economy.grant_character(context.data, context.season, context.mode_id, context.squad, &chess_id)?;
                }
            }
            "use_equip_spe_goods_first_bond" => {
                let option_count = effect.number("option_count")?;
                if !(1..=16).contains(&option_count) {
                    return Err(effect.invalid_parameter("option_count"));
                }
                // A special store is consumed by one choice, regardless of how many offers it contains.
                if effect.number("select_count")? != 1 {
                    return Err(effect.invalid_parameter("select_count"));
                }
                let bond = target_bonds.next()
                    .ok_or_else(|| RuleError::bad_request("卫戍协议目标干员没有第一盟约"))?;
                let normalize = |id: &str| context.season["chessNormalIdLookupDict"][id].as_str();
                let target_normal = normalize(target_chess.as_str()).unwrap_or(&target_chess);
                let mut pool = economy.reward_candidates(context, economy.shop_level)?;
                pool.retain(|good| {
                    normalize(good.chess_id.as_str()).unwrap_or(&good.chess_id) != target_normal
                        && economy.intrinsic.has_bond(context.season, &good.chess_id, bond)
                });
                if pool.is_empty() {
                    return Err(RuleError::bad_request("卫戍协议没有符合条件的寻呼干员"));
                }

                let mut offers = std::collections::BTreeMap::new();
                for slot in 0..option_count {
                    let Some(pick) = economy.sample(pool.len()) else { break };
                    let mut offer = pool.swap_remove(pick);
                    offer.slot_id = slot;
                    offer.price = 0;
                    offers.insert(slot, offer);
                }
                economy.enqueue_special_goods(offers);
            }
            "use_equip_spe_goods_equip" => {
                let options = special_count(&effect, "option_count")?;
                let choices = special_count(&effect, "select_count")?;
                let offers = economy.special_equipment_offers(context.season, options)?;
                if offers.len() < usize::from(choices) {
                    return Err(RuleError::bad_request("卫戍协议可供特招的装备不足"));
                }
                economy.enqueue_special_choices(offers, choices);
            }
            "equip_use_main_bond" => {
                let bond = target_bonds.next().filter(|id| !id.is_empty())
                    .ok_or_else(|| RuleError::bad_request("卫戍协议目标干员没有第一盟约"))?;
                economy.refresh_for_equipment_bond(
                    context.data, context.season, context.mode_id, context.squad, bond,
                )?;
            }
            "equip_use_deploy" => {
                let count = u8::try_from(effect.number("count")?).ok()
                    .filter(|count| *count > 0).ok_or_else(|| effect.invalid_parameter("count"))?;
                economy.increase_deployment(context.season, count)?;
            }
            "equip_destory_skill_pool" => {
                self.open_die_choice(context, economy, effect.text("choice_event")?, inst_id)?;
            }
            "equip_tier_recr_gift" => {
                // Only the room may authorize a verified multiplayer recipient.
                let mode = &context.season["modeDataDict"][context.mode_id]["modeType"];
                if (*mode == "MULTI" || *mode == 2) && !team_beacon {
                    return Err(RuleError::bad_request("同盟模拟的信标需要可接收此干员的队友"));
                }
                let normal = context.season["chessNormalIdLookupDict"][&target_chess]
                    .as_str().unwrap_or(&target_chess);
                if !context.season["diyChessDict"][normal].is_null() {
                    return Err(RuleError::bad_request("信标不能用于自编干员"));
                }
                let tier = character_tier(context.season, normal)?;
                let count = special_count(&effect, "refresh_cnt")?;
                let choices = special_count(&effect, "choice_cnt")?;
                let mut pool = economy.reward_candidates(context, tier)?;
                pool.retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier));
                if pool.len() < usize::from(count) || choices > count {
                    return Err(RuleError::bad_request("卫戍协议信标的同阶干员不足"));
                }
                let mut offers = std::collections::BTreeMap::new();
                for slot in 0..i32::from(count) {
                    let pick = economy.sample(pool.len()).expect("validated candidate count");
                    let mut offer = pool.swap_remove(pick);
                    offer.slot_id = slot;
                    offer.price = 0;
                    offers.insert(slot, offer);
                }
                economy.sacrifice_character(context, target_inst)?;
                economy.enqueue_special_choices(offers, choices);
            }
            "use_equip_upgrade_char" => {
                economy.promote_character(context.data, context.season, context.mode_id, context.squad, target_inst)?;
            }
            "use_equip_bond_layer" => {
                economy.grant_bond_layers(
                    context.data, context.season, context.mode_id, target_bonds, effect.number("layer")?,
                )?;
            }
            _ => unreachable!("matched consumable effect"),
        }
        Ok(true)
    }
}

fn special_count(effect: &super::Buff<'_>, key: &str) -> Result<u8, RuleError> {
    u8::try_from(effect.number(key)?)
        .ok().filter(|count| (1..=16).contains(count))
        .ok_or_else(|| effect.invalid_parameter(key))
}

fn consumable_count(effect: &super::Buff<'_>) -> Result<usize, RuleError> {
    usize::try_from(effect.number("count")?)
        .ok()
        .filter(|count| (1..=16).contains(count))
        .ok_or_else(|| effect.invalid_parameter("count"))
}

pub(super) fn character_prices<'a>(
    season: &'a Value,
    chess_id: &str,
) -> Result<&'a Value, RuleError> {
    let tier = character_tier(season, chess_id)?;
    let golden = season["charChessDataDict"][chess_id]["isGolden"].as_bool();
    season["shopCharChessInfoData"][tier.to_string()]
        .as_array()
        .and_then(|prices| {
            prices
                .iter()
                .find(|row| row["isGolden"].as_bool() == golden)
        })
        .ok_or_else(|| RuleError::internal("缺少卫戍协议干员商品价格"))
}

pub(super) fn character_tier(season: &Value, chess_id: &str) -> Result<i32, RuleError> {
    let normal = season["chessNormalIdLookupDict"][chess_id]
        .as_str()
        .unwrap_or(chess_id);
    integer(&season["charShopChessDatas"][normal]["chessLevel"])
}

pub(super) fn reward_tier(pool: &str) -> Option<i32> {
    pool.strip_prefix("pool_chess_shop_")
        .and_then(|name| name.strip_suffix("_reward"))
        .and_then(|number| number.parse::<i32>().ok())
        .filter(|tier| (1..=6).contains(tier))
}

fn positive(buff: &super::Buff<'_>, key: &str) -> Result<i32, RuleError> {
    let value = buff.number(key)?;
    if value <= 0 {
        return Err(buff.invalid_parameter(key));
    }
    Ok(value)
}

fn integer(value: &Value) -> Result<i32, RuleError> {
    value
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| RuleError::internal("卫戍协议调度价格或等阶无效"))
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
