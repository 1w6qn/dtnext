use super::super::data;
use super::*;

impl EffectState {
    pub(in super::super) fn grant_preparation_rewards(
        &mut self,
        context: EffectContext<'_>,
        economy: &mut Economy,
    ) -> RuleResult {
        let mut prepared = economy.clone();
        let mut effects = self.clone();
        let season = context.season;
        effects.retry_reward_characters(&context, &mut prepared)?;
        effects.retry_reward_equipment(season, &mut prepared)?;
        let band_id = self.directive_band(season, context.band_id);
        effects.grant_band_rewards(&context, &mut prepared, band_id)?;
        effects.open_directive_choice(&context, &prepared)?;
        effects.grant_round_recruits(&context, &mut prepared)?;
        garrison::start_round(&context, &mut prepared, &mut effects)?;
        effects.retry_reward_characters(&context, &mut prepared)?;
        effects.retry_reward_equipment(season, &mut prepared)?;
        effects.on_new_characters(&context, economy, &mut prepared)?;
        prepared.refresh_item_bonds(&context)?;
        let mut bonds = prepared.bonds.clone();
        garrison::preparation_bonds(season, &prepared, &mut bonds, "SERVER_PREP_START", &effects)?;
        prepared.bonds = bonds;
        self.commit_shop(&context, economy, effects, prepared, false)
    }

    fn grant_band_rewards(
        &mut self,
        context: &EffectContext<'_>,
        prepared: &mut Economy,
        band_id: &str,
    ) -> RuleResult {
        let season = context.season;
        for buff in band_buffs(season, band_id).filter(|row| {
            matches!(
                row.key,
                FIXED_ROUND_REWARD
                    | "prep_start_gain_chess_from_pool_in_round"
                    | "prep_start_random_equip_in_round"
            )
        }) {
            if buff.number("round")? != i32::from(context.round) {
                continue;
            }
            if buff.key == "prep_start_random_equip_in_round" {
                let tier = prepared.shop_level;
                if let Some(chess) = prepared.draw_reward_equipment(context, tier)? {
                    self.grant_selected_equipment(season, prepared, &chess)?;
                }
                continue;
            }
            let count = buff.number("count")?;
            let kind = buff.text("type")?;
            if buff.key == FIXED_ROUND_REWARD {
                if !(1..=16).contains(&count) {
                    return Err(buff.invalid_parameter("count"));
                }
                let chess = buff.text("chess")?;
                for _ in 0..count {
                    match kind {
                        "char" => self.grant_or_defer_character(context, prepared, chess)?,
                        "equip" => self.grant_fixed_equipment(season, prepared, chess)?,
                        _ => return Err(buff.invalid_parameter("type")),
                    }
                }
                continue;
            }
            let pool = buff.text("pool")?;
            let tier = shop::reward_tier(pool).or_internal("卫戍协议干员奖励池无效")?;
            RuleError::internal_if(kind != "char" || count <= 0, "卫戍协议回合奖励无效")?;
            let candidates = context.tier_rewards(prepared, tier)?;
            self.grant_random_recruits(context, prepared, &candidates, count)?;
        }
        Ok(())
    }

    pub fn end_preparation(
        &mut self,
        season: &Value,
        version_id: &str,
        band_id: &str,
        economy: &mut Economy,
        round: u8,
    ) -> RuleResult {
        let band_id = self.directive_band(season, band_id);
        let carry = carry_over(season, band_id, economy.coin)?;
        let mut bonds = economy.bonds.clone();
        equipment_layers(season, economy, &mut bonds)?;
        self.add_tier_layers(season, band_id, economy, &mut bonds, round)?;
        activated_layers(season, version_id, band_id, economy, &mut bonds)?;
        let next_round_coin =
            garrison::preparation_bonds(season, economy, &mut bonds, "SERVER_PREP_FIN", self)?;
        let sale_prices = garrison::end_sale_prices(season, economy, self)?;
        self.finish_skill_preparation(season, band_id, round, economy)?;
        self.activate_seat_tactics(economy);
        self.directive_choice = None;
        self.credit_next_round(next_round_coin)?;
        self.carry_coin = carry;
        if data::is_regulation_version(version_id) {
            economy.discard_overflow_equipment();
            economy.overflow_character_rewards.clear();
            for id in self.overflow_rewards.drain(..) {
                economy.release_equipment_reward(&id);
            }
        }
        for (id, price) in sale_prices {
            if let Some(unit) = economy.characters.get_mut(&id) {
                unit.sold_price = price;
            }
        }
        economy.bonds = bonds;
        Ok(())
    }

    fn add_tier_layers(
        &self,
        season: &Value,
        band_id: &str,
        economy: &Economy,
        bonds: &mut BTreeMap<String, BondStatus>,
        round: u8,
    ) -> RuleResult {
        let strategy = shop_level_effect(season, band_id, economy.shop_level)?;
        for buff in
            buffs(season, strategy).filter(|row| row.key == "prep_finish_char_bond_add_layer")
        {
            let layer = buff.number("layer")?;
            let characters = characters_by_tier(season, economy)?;
            let mut rng =
                StdRng::seed_from_u64((u64::from(self.seed as u32) << 8) | u64::from(round));
            for candidates in characters.values() {
                let unit = candidates[rng.gen_range(0..candidates.len())];
                garrison::add_layers(
                    season,
                    bonds,
                    economy.character_bond_ids(season, unit),
                    layer,
                );
            }
        }
        Ok(())
    }
}

fn carry_over(season: &Value, band_id: &str, coin: i32) -> RuleResult<i32> {
    let mut carry = 0;
    for buff in band_buffs(season, band_id).filter(|row| row.key == "coin_carry_over") {
        let threshold = buff.number("capital")?;
        let interest = if coin >= threshold {
            buff.number("interest")?.min(buff.number("max")?)
        } else {
            0
        };
        carry = add_coin(coin, interest)?;
    }
    Ok(carry)
}

fn equipment_layers(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
) -> RuleResult {
    for carrier in economy.characters.values() {
        let mut layers = 0;
        for item in carrier
            .equip_inst_ids
            .iter()
            .filter_map(|id| economy.equipment.get(id))
        {
            if let Some(effect) = buffs(
                season,
                season["trapChessDataDict"][&item.chess_id]["effectId"].str_or_empty(),
            )
            .find(|effect| effect.key == "prep_end_act_bond")
            {
                layers += effect.number("count")?;
            }
        }
        if layers > 0 {
            garrison::add_layers(
                season,
                bonds,
                economy.character_bond_ids(season, carrier),
                layers,
            );
        }
    }
    Ok(())
}

fn activated_layers(
    season: &Value,
    version_id: &str,
    band_id: &str,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
) -> RuleResult {
    for (id, bond) in &economy.bonds {
        if !bond.is_active {
            continue;
        }
        let effect = bond_effect(season, band_id, id);
        for buff in buffs(season, effect).filter(|row| row.key == "bond_activated_add_layer") {
            let checked_bond = buff.text("bond")?;
            let board_count = if data::is_regulation_version(version_id) {
                // 助力激活按干员去重，强化档则允许同名的初始与精锐各计一次。
                economy
                    .deployed()
                    .filter(|unit| {
                        economy
                            .character_bond_ids(season, unit)
                            .contains(checked_bond)
                    })
                    .map(|unit| unit.chess_id.as_str())
                    .collect::<BTreeSet<_>>()
                    .len() as i32
            } else {
                economy
                    .bonds
                    .get(checked_bond)
                    .map_or(0, |row| row.char_cnt)
            };
            let layer = if board_count >= buff.number("count")? {
                buff.number("more_layer")?
            } else {
                buff.number("layer")?
            };
            for (id, status) in bonds.iter_mut() {
                add_activated_bond_layer(season, id, status, layer);
            }
        }
    }
    Ok(())
}

fn characters_by_tier<'a>(
    season: &Value,
    economy: &'a Economy,
) -> RuleResult<BTreeMap<i64, Vec<&'a Character>>> {
    let mut by_tier = BTreeMap::<i64, Vec<&Character>>::new();
    for unit in economy.deployed() {
        let normal_id = normal_id(season, &unit.chess_id);
        let tier = season["charShopChessDatas"][normal_id]["chessLevel"]
            .as_i64()
            .or_internal("缺少卫戍协议调度干员等阶")?;
        by_tier.entry(tier).or_default().push(unit);
    }
    Ok(by_tier)
}
