use super::*;

impl EffectState {
    pub(in super::super) fn grant_round_recruits(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> RuleResult {
        for buff in self
            .directive_buffs(context)
            .filter(|row| row.key == "gain_bond_char_per_round")
        {
            let elapsed = i32::from(context.round) - buff.positive("round")?;
            if elapsed >= 0 && elapsed % buff.positive("preround")? == 0 {
                self.grant_faction_recruits(
                    context,
                    economy,
                    buff.text("bond")?,
                    buff.positive("count")?,
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::multiplayer::autochess) fn grant_reinforcements(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        bond: &str,
        count: i32,
    ) -> RuleResult {
        let mut next = economy.clone();
        let mut effects = self.clone();
        effects.grant_faction_recruits(context, &mut next, bond, count)?;
        self.commit_shop(context, economy, effects, next, true)
    }

    pub(super) fn grant_faction_recruits(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        bond: &str,
        count: i32,
    ) -> RuleResult {
        let pool = context.bond_rewards(economy, economy.shop_level, bond)?;
        self.grant_random_recruits(context, economy, &pool, count)
    }

    pub(in super::super) fn grant_random_recruits(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        pool: &[ShopGood],
        count: i32,
    ) -> RuleResult {
        for _ in 0..count {
            let id = some_or!(economy.draw_reward_character(context, pool)?, break);
            self.grant_or_defer_character(context, economy, &id)?;
        }
        Ok(())
    }

    pub(in super::super) fn grant_fixed_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        chess_id: &str,
    ) -> RuleResult {
        if !economy.equipment_available(season, chess_id) {
            return Ok(());
        }
        self.grant_selected_equipment(season, economy, chess_id)
    }

    pub(in crate::multiplayer::autochess) fn grant_selected_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        chess_id: &str,
    ) -> RuleResult {
        if !economy.try_receive_equipment(season, chess_id, 0)? {
            economy.reserve_equipment_reward(chess_id);
            self.overflow_rewards.push(chess_id.to_owned());
        }
        Ok(())
    }

    pub(in crate::multiplayer::autochess) fn count_deferred_equipment(
        &self,
        used: &mut EquipmentStock,
    ) {
        for chess_id in &self.overflow_rewards {
            used.include(chess_id);
        }
    }

    pub(in super::super) fn grant_equipment_pool(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        pool_id: &str,
        count: u8,
    ) -> RuleResult {
        let (common, rare) = garrison_pools::equipment_cards(season, pool_id)?;
        for _ in 0..count {
            let pools = if !rare.is_empty() && economy.sample(garrison_pools::RARE_ODDS) == Some(0)
            {
                [&rare, &common]
            } else {
                [&common, &rare]
            };
            let selected = pools
                .into_iter()
                .filter(|pool| !pool.is_empty())
                .find_map(|pool| {
                    economy
                        .sample_equipment(season, pool.iter().copied(), false)
                        .map(|index| pool[index])
                });
            let chess_id = some_or!(selected, break);
            self.grant_selected_equipment(season, economy, chess_id)?;
        }
        Ok(())
    }

    pub(in super::super) fn grant_character_pool(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        pool_id: &str,
        count: u8,
    ) -> RuleResult {
        let members = garrison_pools::character_members(pool_id)?;
        let mut pool = economy.reward_candidates(context, 6)?;
        pool.retain(|good| {
            context.season["charShopChessDatas"][&good.chess_id]["charId"]
                .as_str()
                .is_some_and(|id| members.contains(&id))
        });
        self.grant_random_recruits(context, economy, &pool, i32::from(count))
    }

    pub(in super::super) fn grant_highest_population(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        source: i32,
        excluded: Option<&str>,
    ) -> RuleResult {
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
        // 赛季只给出最大人口条件，并列时按盟约编号排序。
        factions.sort_by_key(|(_, bond)| bond.bond_identifier);
        let pool = economy.reward_candidates(context, economy.shop_level)?;
        let omitted = excluded.map(|id| normal_id(context.season, id));
        for (id, _) in factions {
            let available: Vec<_> = pool
                .iter()
                .filter(|good| {
                    Some(good.chess_id.as_str()) != omitted
                        && economy
                            .intrinsic
                            .has_bond(context.season, &good.chess_id, id)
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

    pub(in super::super) fn queue_sale_recruit(
        &self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        tier: i32,
        source: i32,
    ) -> RuleResult {
        let pool = context.tier_rewards(economy, tier)?;
        let mut rng = self.reward_rng(context.round, source);
        let offers =
            sample_special_offers(pool, 3, |remaining| Some(rng.gen_range(0..remaining.len())));
        economy.enqueue_special_goods(offers);
        Ok(())
    }

    pub(in crate::multiplayer::autochess) fn receive_team_beacon(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        chess_id: &str,
    ) -> RuleResult<bool> {
        let mut next = economy.clone();
        if !next.try_grant_character(context, chess_id)? {
            return Ok(false);
        }
        self.commit_shop(context, economy, self.clone(), next, true)?;
        Ok(true)
    }

    pub(in super::super) fn grant_or_defer_character(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        chess_id: &str,
    ) -> RuleResult {
        if !economy.try_grant_character(context, chess_id)? {
            economy
                .overflow_character_rewards
                .push_back(chess_id.to_owned());
        }
        Ok(())
    }

    pub(in super::super) fn reward_rng(&self, round: u8, source: i32) -> StdRng {
        StdRng::seed_from_u64(
            (u64::from(self.seed as u32) << 32)
                ^ (u64::from(round) << 24)
                ^ u64::from(source as u32),
        )
    }

    pub(in super::super) fn retry_reward_characters(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
    ) -> RuleResult {
        // 每次只释放当前这一份，其他待领干员仍占库存，满仓重排的项留到下次。
        for _ in 0..economy.overflow_character_rewards.len() {
            let Some(id) = economy.overflow_character_rewards.pop_front() else {
                break;
            };
            self.grant_or_defer_character(context, economy, &id)?;
        }
        Ok(())
    }

    pub(in super::super) fn retry_reward_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
    ) -> RuleResult {
        for id in std::mem::take(&mut self.overflow_rewards) {
            // 待领份额转入装备区，即使其他席位买入旧货架商品导致超额，也无需再抽库存。
            economy.release_equipment_reward(&id);
            self.grant_selected_equipment(season, economy, &id)?;
        }
        Ok(())
    }
}
