use super::*;

const EQUIP: u8 = 1;

impl EffectState {
    pub(super) fn use_no_target(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        id: &str,
        effect: &Buff<'_>,
        rng: &mut StdRng,
    ) -> RuleResult {
        match effect.key {
            "skill_gain_gold_cd_by_gold" => {
                let min = effect.number("mingold")?;
                let max = effect.number("maxgold")?;
                if min <= 0 || max < min || max > i32::from(u8::MAX) {
                    return Err(effect.invalid_parameter("maxgold"));
                }
                let reward = rng.gen_range(min..=max);
                economy.coin = add_coin(economy.coin, reward)?;
                self.progress_mut(id).available_round = context.round.saturating_add(reward as u8);
            }
            "skill_next_equip_buy_discount" => {
                if effect.number("times")? != 1 {
                    return Err(effect.invalid_parameter("times"));
                }
                self.equipment_discount = self
                    .equipment_discount
                    .saturating_add(effect.number("count")?);
            }
            "skill_gain_bond_char" => {
                self.gain_bond_characters(context, economy, id, effect, rng)?
            }
            "skill_take_shop_char" | "skill_gain_all_shop_char" => {
                self.take_shop_characters(context, economy, id, effect, rng)?;
            }
            "skill_refresh_shop_high_tier"
            | "skill_refresh_shop_bond_char"
            | "skill_refresh_shop_board_char" => {
                let preferred = preferred_refresh(context, economy, effect, rng)?;
                economy.refresh_for_skill(context, &preferred)?;
                self.after_shop_refresh(context.season, context.band_id, context.round, economy)?;
            }
            "skill_change_shop_equip" => economy.refresh_equipment_for_skill(context)?,
            _ => return Err(unavailable()),
        }
        Ok(())
    }

    fn gain_bond_characters(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        id: &str,
        effect: &Buff<'_>,
        rng: &mut StdRng,
    ) -> RuleResult {
        let bond = effect.text("bond")?;
        let available = context.bond_rewards(economy, economy.shop_level, bond)?;
        let count = reward_count(effect)?;
        if count == 0 || available.len() < count {
            return Err(unavailable());
        }
        for good in available.choose_multiple(rng, count) {
            economy.grant_character(context, &good.chess_id)?;
        }
        if buffs(context.season, id).any(|buff| {
            matches!(
                buff.key,
                "skill_cost_round_grow_reset_on_use" | "skill_cost_reduce_on_buy_bond"
            )
        }) {
            self.progress_mut(id).cost_discount = 0;
        }
        Ok(())
    }

    fn take_shop_characters(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        id: &str,
        effect: &Buff<'_>,
        rng: &mut StdRng,
    ) -> RuleResult {
        let mut slots: Vec<_> = economy
            .goods
            .iter()
            .filter(|(_, good)| i32::from(good.chess_type) == CHAR)
            .map(|(slot, _)| *slot)
            .collect();
        if slots.is_empty() {
            return Err(unavailable());
        }
        if effect.key == "skill_take_shop_char" {
            let count = reward_count(effect)?;
            slots.shuffle(rng);
            slots.truncate(count);
        } else {
            self.progress_mut(id).cost_discount = 0;
        }
        for slot in slots {
            let good = economy.goods.remove(&slot).ok_or_else(unavailable)?;
            if effect.key == "skill_gain_all_shop_char" {
                self.grant_or_defer_character(context, economy, &good.chess_id)?;
            } else {
                economy.grant_character(context, &good.chess_id)?;
            }
        }
        Ok(())
    }

    pub(super) fn mark_shop_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        effect: &Buff<'_>,
        slot: i32,
    ) -> RuleResult {
        let good = economy.goods.get(&slot).ok_or_else(unavailable)?;
        let item = &season["trapChessDataDict"][&good.chess_id];
        // V3_1 中商店消耗品的持续时间为零。
        if good.chess_type != EQUIP
            || item["trapDuration"]
                .as_i64()
                .is_none_or(|duration| duration == 0)
        {
            return Err(unavailable());
        }
        // _ProcessBattleGiveAllEquip 会用 GetChessIdByIdentifier 解析 effectParam。
        self.mark_battle_effect(
            season,
            effect,
            good.chess_identifier,
            BattleSkillTarget::Equipment,
        )?;
        economy.goods.remove(&slot);
        Ok(())
    }
}

fn reward_count(effect: &Buff<'_>) -> RuleResult<usize> {
    usize::try_from(effect.number("count")?).map_err(|_| effect.invalid_parameter("count"))
}

fn preferred_refresh(
    context: &EffectContext<'_>,
    economy: &Economy,
    effect: &Buff<'_>,
    rng: &mut StdRng,
) -> RuleResult<Vec<ShopGood>> {
    let tier = if effect.key == "skill_refresh_shop_high_tier" {
        economy
            .shop_level
            .saturating_add(effect.number("lv_up")?)
            .min(6)
    } else {
        economy.shop_level
    };
    let mut candidates = economy.recruit_candidates(context, tier, RecruitSource::Refresh)?;
    match effect.key {
        "skill_refresh_shop_high_tier" => {
            candidates
                .retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier));
        }
        "skill_refresh_shop_bond_char" => {
            let bond = effect.text("bond")?;
            candidates.retain(|good| {
                economy
                    .intrinsic
                    .has_bond(context.season, &good.chess_id, bond)
            });
        }
        "skill_refresh_shop_board_char" => {
            let deployed: BTreeSet<_> = economy
                .deployed()
                .map(|unit| normal_id(context.season, &unit.chess_id))
                .collect();
            candidates.retain(|good| deployed.contains(good.chess_id.as_str()));
        }
        _ => return Err(unavailable()),
    }
    candidates.shuffle(rng);
    if effect.key != "skill_refresh_shop_board_char" {
        let count = reward_count(effect)?;
        candidates.truncate(count);
    }
    Ok(candidates)
}

pub(super) fn replace_shop_character(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effect: &Buff<'_>,
    slot: i32,
    rng: &mut StdRng,
) -> RuleResult {
    let original = economy.goods.get(&slot).ok_or_else(unavailable)?;
    if i32::from(original.chess_type) != CHAR {
        return Err(unavailable());
    }
    let tier = character_tier(context.season, &original.chess_id)?;
    let mut candidates = economy.recruit_candidates(context, tier, RecruitSource::Exchange)?;
    match effect.key {
        "skill_transform_char_same_tier" => candidates
            .retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier)),
        "skill_remove_gain_bond_char" if effect.number("in_shop")? == 1 => {
            let bond = effect.text("bond")?;
            candidates.retain(|good| {
                economy
                    .intrinsic
                    .has_bond(context.season, &good.chess_id, bond)
            });
        }
        _ => return Err(unavailable()),
    }
    candidates.retain(|good| good.chess_id != original.chess_id);
    let mut replacement = candidates.choose(rng).cloned().ok_or_else(unavailable)?;
    replacement.slot_id = slot;
    replacement.is_frozen = original.is_frozen;
    economy.goods.insert(slot, replacement);
    Ok(())
}
