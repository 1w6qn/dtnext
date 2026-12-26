use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Consumable {
    RandomCoin,
    RoundIncome,
    BondLayers,
    CoinJar,
    NextGold,
    TakeShop,
    RecruitBond,
    RecruitTier,
    Promote,
    BondOffers,
    EquipmentOffers,
    RefreshBond,
    Deployment,
    DirectiveChoice,
    Beacon,
}

impl Consumable {
    fn from_key(key: &str, regulation: bool) -> Option<Self> {
        Some(match key {
            "equip_destory_gain_random_coin" => Self::RandomCoin,
            "gain_coin_when_round_start" => Self::RoundIncome,
            "use_equip_bond_layer" => Self::BondLayers,
            _ if !regulation => return None,
            COIN_JAR_EFFECT => Self::CoinJar,
            "use_equip_next_gold" => Self::NextGold,
            "use_equip_take_shop" => Self::TakeShop,
            "equip_destory_first_bond_char" => Self::RecruitBond,
            "use_equip_reward_same_tier" => Self::RecruitTier,
            "use_equip_upgrade_char" => Self::Promote,
            "use_equip_spe_goods_first_bond" => Self::BondOffers,
            "use_equip_spe_goods_equip" => Self::EquipmentOffers,
            "equip_use_main_bond" => Self::RefreshBond,
            "equip_use_deploy" => Self::Deployment,
            "equip_destory_skill_pool" => Self::DirectiveChoice,
            "equip_tier_recr_gift" => Self::Beacon,
            _ => return None,
        })
    }
}

impl EffectState {
    pub(super) fn use_consumable(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
        team_beacon: bool,
    ) -> RuleResult<bool> {
        let inst_id = some_or!(argument(args, "equipChessInstId"), return Ok(false));
        let item = some_or!(economy.equipment.get(&inst_id), return Ok(false));
        let item_effect =
            context.season["trapChessDataDict"][&item.chess_id]["effectId"].str_or_empty();
        let regulation = !context.data.is_legacy();

        let Some((kind, effect)) = buffs(context.season, item_effect)
            .find_map(|effect| Some((Consumable::from_key(effect.key, regulation)?, effect)))
        else {
            return Ok(false);
        };
        let unit = argument(args, "charChessInstId")
            .and_then(|id| economy.characters.get(&id))
            .or_bad_request("卫戍协议干员实例不存在")?;
        let target_inst = unit.inst_id;
        let held_rounds = item.coin_jar_rounds;
        let target_chess = unit.chess_id.clone();
        let mut target_bonds = economy.intrinsic.ids(context.season, &target_chess);

        economy.apply_to_candidate(
            context,
            "destroyChess",
            &json!({"instId": inst_id, "chessType": 1}),
        )?;

        match kind {
            Consumable::CoinJar => pay_coin_jar(economy, effect, held_rounds)?,
            Consumable::RandomCoin => {
                let min = effect.number("min")?;
                let max = effect.number("max")?;
                if min < 0 || max < min {
                    return Err(effect.invalid_parameter("max"));
                }
                let seed = (u64::from(self.seed as u32) << 32) | u64::from(inst_id as u32);
                let reward = StdRng::seed_from_u64(seed).gen_range(min..=max);
                economy.coin = add_coin(economy.coin, reward)?;
            }

            Consumable::RoundIncome => {
                self.next_round_income_bonus =
                    add_coin(self.next_round_income_bonus, effect.number("count")?)?;
            }

            Consumable::NextGold => self.credit_next_round(effect.number("count")?)?,
            Consumable::TakeShop => take_shop(context, economy, effect)?,
            Consumable::RecruitBond | Consumable::RecruitTier => {
                recruit(
                    context,
                    economy,
                    effect,
                    &target_chess,
                    target_bonds,
                    kind == Consumable::RecruitTier,
                )?;
            }
            Consumable::BondOffers => {
                bond_offers(context, economy, effect, &target_chess, target_bonds)?
            }
            Consumable::EquipmentOffers => {
                let options = special_count(&effect, "option_count")?;
                let choices = special_count(&effect, "select_count")?;
                let offers = economy.special_equipment_offers(
                    context.season,
                    economy.shop_level,
                    options,
                )?;
                RuleError::reject_if(
                    offers.len() < usize::from(choices),
                    "卫戍协议可供特招的装备不足",
                )?;
                economy.enqueue_special_choices(offers, choices);
            }

            Consumable::RefreshBond => {
                let bond = target_bonds
                    .next()
                    .filter(|id| !id.is_empty())
                    .or_bad_request("卫戍协议目标干员没有第一盟约")?;
                economy.refresh_for_equipment_bond(context, bond)?;
            }

            Consumable::Deployment => {
                economy.increase_deployment(context.season, effect.positive_byte("count")?)?
            }
            Consumable::DirectiveChoice => {
                self.open_die_choice(context, economy, effect.text("choice_event")?, inst_id)?
            }
            Consumable::Beacon => beacon(
                context,
                economy,
                effect,
                target_inst,
                &target_chess,
                team_beacon,
            )?,
            Consumable::Promote => economy.promote_character(context, target_inst)?,
            Consumable::BondLayers => {
                economy.grant_bond_layers(context, target_bonds, effect.number("layer")?)?
            }
        }
        Ok(true)
    }
}

fn pay_coin_jar(economy: &mut Economy, effect: Buff<'_>, held_rounds: u8) -> RuleResult {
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
        .min(MAX_COIN);
    economy.coin = add_coin(economy.coin, payout)?;

    Ok(())
}

fn take_shop(context: &EffectContext<'_>, economy: &mut Economy, effect: Buff<'_>) -> RuleResult {
    let mut slots: Vec<_> = economy
        .goods
        .iter()
        .filter_map(|(&slot, good)| (good.chess_type == 0).then_some(slot))
        .collect();
    let count = usize::from(special_count(&effect, "count")?);
    RuleError::reject_if(slots.len() < count, "卫戍协议调度中心的干员不足")?;
    for _ in 0..count {
        let pick = economy.sample(slots.len()).expect("validated shop count");
        let slot = slots.swap_remove(pick);
        let good = economy
            .goods
            .remove(&slot)
            .expect("sampled existing shop slot");
        economy.grant_character(context, &good.chess_id)?;
    }

    Ok(())
}

fn recruit<'a>(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effect: Buff<'_>,
    target_chess: &str,
    mut target_bonds: impl Iterator<Item = &'a str>,
    same_tier: bool,
) -> RuleResult {
    let normal = normal_id(context.season, target_chess);
    let owned = economy
        .characters
        .values()
        .filter(|u| u.chess_id == normal)
        .count();
    let choices = if same_tier && owned >= 2 {
        vec![normal.to_owned()]
    } else {
        let first_bond = target_bonds.next();
        let tier = if same_tier {
            character_tier(context.season, normal)?
        } else {
            6
        };
        let mut candidates = economy.reward_candidates(context, tier)?;
        if same_tier {
            candidates
                .retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier));
        } else {
            let bond = first_bond.or_bad_request("卫戍协议目标干员没有第一盟约")?;
            candidates.retain(|good| {
                economy
                    .intrinsic
                    .has_bond(context.season, &good.chess_id, bond)
            });
        }
        let count = if same_tier {
            1
        } else {
            usize::from(special_count(&effect, "count")?)
        };
        RuleError::reject_if(candidates.len() < count, "卫戍协议道具的可用招募候选不足")?;
        let mut choices = Vec::with_capacity(count);
        for _ in 0..count {
            let pick = economy
                .sample(candidates.len())
                .expect("validated candidate count");
            choices.push(candidates.swap_remove(pick).chess_id);
        }
        choices
    };
    for chess_id in choices {
        economy.grant_character(context, &chess_id)?;
    }

    Ok(())
}

fn bond_offers<'a>(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effect: Buff<'_>,
    target_chess: &str,
    mut target_bonds: impl Iterator<Item = &'a str>,
) -> RuleResult {
    let option_count = special_count(&effect, "option_count")?;
    // 此类特招一次只能选一个选项。
    if effect.number("select_count")? != 1 {
        return Err(effect.invalid_parameter("select_count"));
    }
    let bond = target_bonds
        .next()
        .or_bad_request("卫戍协议目标干员没有第一盟约")?;
    let target_normal = normal_id(context.season, target_chess);
    let mut pool = context.bond_rewards(economy, economy.shop_level, bond)?;
    pool.retain(|good| normal_id(context.season, &good.chess_id) != target_normal);
    RuleError::reject_if(pool.is_empty(), "卫戍协议没有符合条件的寻呼干员")?;

    let offers = sample_special_offers(pool, option_count, |remaining| {
        economy.sample(remaining.len())
    });
    economy.enqueue_special_goods(offers);

    Ok(())
}

fn beacon(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effect: Buff<'_>,
    target_inst: i32,
    target_chess: &str,
    team_beacon: bool,
) -> RuleResult {
    // 同盟模拟由房间确认接收方。
    let mode = &context.mode()["modeType"];
    RuleError::reject_if(
        (*mode == "MULTI" || *mode == 2) && !team_beacon,
        "同盟模拟的信标需要可接收此干员的队友",
    )?;
    let normal = normal_id(context.season, target_chess);
    RuleError::reject_if(
        !context.season["diyChessDict"][normal].is_null(),
        "信标不能用于自编干员",
    )?;
    let tier = character_tier(context.season, normal)?;
    let count = special_count(&effect, "refresh_cnt")?;
    let choices = special_count(&effect, "choice_cnt")?;
    let pool = context.tier_rewards(economy, tier)?;
    RuleError::reject_if(
        pool.len() < usize::from(count) || choices > count,
        "卫戍协议信标的同阶干员不足",
    )?;
    let offers = sample_special_offers(pool, count, |remaining| economy.sample(remaining.len()));
    economy.sacrifice_character(context, target_inst)?;
    economy.enqueue_special_choices(offers, choices);

    Ok(())
}

fn special_count(effect: &Buff<'_>, key: &str) -> RuleResult<u8> {
    u8::try_from(effect.number(key)?)
        .ok()
        .filter(|count| (1..=16).contains(count))
        .ok_or_else(|| effect.invalid_parameter(key))
}
