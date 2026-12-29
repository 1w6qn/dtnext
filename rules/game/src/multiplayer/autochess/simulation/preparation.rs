use super::*;

pub(super) fn begin_round(run: &mut Run, data: &AutoChessData, season: &Value, now: i64) -> RuleResult {
    prepare_round_economy(run, data, season)?;
    let special = round_special(run, data, season, std::iter::once(&*run), now)?;
    enter_preparation(run, special, now);
    Ok(())
}

pub(super) fn prepare_round_economy(run: &mut Run, data: &AutoChessData, season: &Value) -> RuleResult {
    let round = run
        .rounds
        .get(&run.round)
        .or_internal("missing AutoChess round")?;
    run.solo_battle_start = None;
    // The pinned content has round timings and strategy effects but no ordinary income table.
    let base_income = (3 + i32::from(run.round)).min(12);
    let income = run
        .effects
        .begin_round(season, &run.band_id, run.round, base_income)?;
    let boss = round.is_boss();
    set_round_board(run, boss, data.is_legacy());
    run.economy.begin_round(
        data,
        season,
        run.effects.directive_band(season, &run.band_id),
        &run.mode_id,
        &run.squad,
        run.round,
        income,
    )?;
    let (context, effects, economy) = run.effect_parts(data, season);
    effects.grant_preparation_rewards(context, economy)
}

pub(super) fn set_round_board(run: &mut Run, boss: bool, legacy: bool) -> bool {
    let changed = if boss {
        run.economy.use_solo_boss_board(legacy)
    } else {
        run.economy.use_solo_normal_board(legacy)
    };
    if legacy || !changed {
        return changed;
    }
    let cells = &run.economy.board_cells.battlefield;
    let offset = if boss {
        SOLO_BOSS_MOVE_OFFSET
    } else {
        -SOLO_BOSS_MOVE_OFFSET
    };
    let mut occupied = BTreeSet::new();
    let mut unmatched = Vec::new();
    for bounty in run.bounties.iter_mut().filter(|b| !b.removed) {
        let Some(position) = &mut bounty.fixed_position else {
            continue;
        };
        if !cells.contains(position) {
            let target = position.saturating_add(offset);
            if !cells.contains(&target) {
                unmatched.push((position, target));
                continue;
            }
            *position = target;
        }
        occupied.insert(*position);
    }
    // 领袖专属格没有普通盘对应格，先保留其他宝藏的原位，再就近放置。
    for (position, target) in unmatched {
        let distance = |cell: i32| {
            (cell >> 16).abs_diff(target >> 16) + (cell & 0xffff).abs_diff(target & 0xffff)
        };
        if let Some(cell) = cells
            .iter()
            .copied()
            .min_by_key(|&cell| (occupied.contains(&cell), distance(cell), cell))
        {
            *position = cell;
            occupied.insert(cell);
        }
    }
    changed
}

pub(super) fn round_special<'a>(
    run: &Run,
    data: &AutoChessData,
    season: &Value,
    participants: impl Iterator<Item = &'a Run>,
    now: i64,
) -> RuleResult<Option<SpecialPreparation>> {
    let context = EffectContext {
        data,
        season,
        mode_id: &run.mode_id,
        squad: &run.squad,
        band_id: &run.band_id,
        round: run.round,
    };
    let seed = (u64::from(run.stage_seed as u32) << 8) | u64::from(run.round);
    let regulation = run.is_regulation();
    SpecialPreparation::open(
        &context,
        regulation.then_some(&run.economy),
        participants.map(|seat| (&seat.economy, &seat.squad)),
        seed,
        now,
    )
}

pub(super) fn enter_preparation(run: &mut Run, special: Option<SpecialPreparation>, now: i64) {
    run.special_preparation = special;
    let regulation = run.is_regulation();
    if let Some(special) = &mut run.special_preparation {
        // Like ordinary preparation, Regulation solo choices wait for the player.
        // The native timer hides both preparation phases in SINGLE mode.
        if regulation && run.mode_id.starts_with("mode_single_") {
            special.fin_ts = 0;
        }
        run.phase = Phase::SpecialPreparation;
        run.deadline = special.fin_ts;
    } else {
        run.phase = Phase::Preparation;
        run.deadline = preparation_deadline(run, now, run.rounds[&run.round].preparation_seconds);
    }
    run.purchases.clear();
}

pub(super) fn boss_force_end_ts(data: &AutoChessData, mode: &str, round: u8, normal_end: i64) -> Option<i64> {
    let decay_seconds = data.shared["turnInfoDataDict"][mode][round.to_string()]
        ["bossTurnHpReduceTime"]
        .as_i64()
        .filter(|&seconds| seconds > 0)?;
    (normal_end > 0).then(|| normal_end.saturating_add(decay_seconds))
}

pub(super) fn begin_battle(run: &mut Run, season: &Value, now: i64) -> RuleResult {
    end_preparation(run, season)?;
    let customer = mystery_customer(
        season,
        std::iter::once(run.effects.directive_band(season, &run.band_id)),
    );
    apply_mystery_customer(run, customer)?;
    start_combat(run, season, now)
}

impl Round {
    pub(super) fn is_boss(&self) -> bool {
        !self.boss_id.is_empty()
    }

    // 规程战斗时限取自 PRTS。快速模式和隐秘领袖的回合号不同，按排程识别领袖战。
    pub(super) fn regulation_battle_seconds(&self, index: u8) -> Option<i64> {
        if self.is_boss() {
            return Some(REGULATION_BOSS_SECONDS);
        }
        Some(match index {
            1..=2 => 45,
            3..=5 => 55,
            6 => 70,
            7..=8 => 85,
            9..=10 => 95,
            11..=13 => 115,
            _ => return None,
        })
    }

    pub(super) fn health(&self, season: &Value, mode: &str) -> i64 {
        season["bossInfoDict"][&self.boss_id]["bloodDataDict"][mode].i64_or_zero()
    }

    pub(super) fn boss_health(&self, season: &Value, mode: &str, missing: &str) -> RuleResult<i32> {
        i32::try_from(self.health(season, mode))
            .ok()
            .filter(|hp| *hp > 0)
            .or_internal(missing)
    }
}

pub(super) fn start_combat(run: &mut Run, season: &Value, now: i64) -> RuleResult {
    let round = run
        .rounds
        .get(&run.round)
        .or_internal("missing AutoChess round")?;
    let regulation = run.is_regulation();
    let battle_seconds = if regulation {
        round
            .regulation_battle_seconds(run.round)
            .or_internal("unsupported Regulation combat round timing")?
    } else {
        round.preparation_seconds
    };
    if regulation {
        run.solo_battle_start = Some(SoloBattleStart {
            hp: run.hp,
            bonds: run.economy.bonds.clone(),
            bond_peaks: Some(run.economy.bond_peaks.clone()),
        });
    }
    run.boss = if !round.is_boss() {
        None
    } else {
        let hp = round.boss_health(season, &run.mode_id, "missing AutoChess boss health")?;
        let spawns = round_enemy_ranges(&run.enemy_plan, run.round)
            .flat_map(|(range, _)| range.map(|id| (id, super::super::boss::SOLO_GROUP)))
            .collect();
        Some(BossSimulation::opening(
            hp,
            run.hp as i16,
            round.boss_reduce_seconds,
            spawns,
            None,
        )?)
    };
    run.phase = Phase::Battle;
    // 到达常规阶段截止时间仍须等待客户端上报战斗结果。
    run.deadline = if regulation || run.boss.is_none() {
        now.saturating_add(battle_seconds)
    } else {
        0
    };
    Ok(())
}

pub(super) fn apply_mystery_customer(run: &mut Run, customer: Option<MysteryCustomer<'_>>) -> RuleResult {
    let Some(customer) = customer else {
        return Ok(());
    };
    let round = run.round;
    if run.rounds[&round].is_boss()
        || run
            .enemy_plan
            .iter()
            .any(|row| row.round == round && row.replaced_enemy_key.is_some())
    {
        return Ok(());
    }
    let waves = run
        .enemy_plan
        .iter()
        .enumerate()
        .filter(|(_, row)| row.round == round && row.effect_instance_id == 0)
        .map(|(index, row)| (index, row.enemy_key.as_str()));
    let (replacements, coin) = customer.replacements(round, run.stage_seed, waves)?;
    for (index, enemy) in replacements {
        let effect = BountyEffect {
            effect_id: customer.effect_id.to_owned(),
            enemy_id: enemy.to_owned(),
            count: run.enemy_plan[index].count,
            coin,
            rounds: 1,
            reward_on_victory: false,
        };
        let effect_instance_id = add_bounty(run, effect, None);
        let row = &mut run.enemy_plan[index];
        row.replaced_enemy_key = Some(std::mem::replace(&mut row.enemy_key, enemy.to_owned()));
        row.effect_instance_id = effect_instance_id;
    }
    Ok(())
}

pub(super) fn end_preparation(run: &mut Run, season: &Value) -> RuleResult {
    run.effects.end_preparation(
        season,
        &run.version_id,
        &run.band_id,
        &mut run.economy,
        run.round,
    )?;
    run.enemy_plan.retain(|spawn| {
        spawn.round != run.round
            || spawn.effect_instance_id == 0
            || spawn.replaced_enemy_key.is_some()
    });
    for bounty in run
        .bounties
        .iter()
        .filter(|bounty| bounty.active(run.round))
    {
        if run.enemy_plan.iter().any(|spawn| {
            spawn.round == run.round && spawn.effect_instance_id == bounty.effect_instance_id
        }) {
            continue;
        }
        run.enemy_plan.push(EnemyPlan {
            enemy_type: 6,
            enemy_key: bounty.effect.enemy_id.clone(),
            replaced_enemy_key: None,
            count: bounty.effect.count,
            action_index: 0,
            round: run.round,
            effect_instance_id: bounty.effect_instance_id,
            fixed_position: bounty.fixed_position,
        });
    }
    run.economy.record_bond_peaks();
    run.economy.end_preparation();
    Ok(())
}

impl ActiveBounty {
    pub(super) fn active(&self, round: u8) -> bool {
        !self.removed
            && round >= self.start_round
            && (self.fixed_position.is_some() || round - self.start_round < self.effect.rounds)
    }
}

pub(super) fn add_bounty(run: &mut Run, effect: BountyEffect, fixed_position: Option<i32>) -> i32 {
    let effect_instance_id = 1 + run.bounties.len() as i32;
    run.bounties.push(ActiveBounty {
        start_round: run.round,
        effect_instance_id,
        effect,
        fixed_position,
        removed: false,
    });
    effect_instance_id
}

pub(super) fn complete_special(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    slot: Option<u8>,
    now: i64,
) -> RuleResult {
    let regulation = run.is_regulation();
    let special = run
        .special_preparation
        .as_mut()
        .or_internal("缺少卫戍协议特殊休整")?;
    let effects = regulation.then_some(&mut run.effects);
    let context = EffectContext {
        data,
        season,
        mode_id: &run.mode_id,
        squad: &run.squad,
        band_id: &run.band_id,
        round: run.round,
    };
    let reward = match slot {
        Some(slot) => special.pick(&context, &mut run.economy, effects, slot)?,
        None => special.timeout(&context, &mut run.economy, effects)?,
    };
    run.economy.refresh_item_bonds(&context)?;
    if let Some(effect) = reward {
        add_bounty(run, effect, None);
    }
    run.phase = Phase::Preparation;
    run.deadline = preparation_deadline(run, now, run.rounds[&run.round].preparation_seconds);
    Ok(())
}

fn preparation_deadline(run: &Run, now: i64, seconds: i64) -> i64 {
    if run.mode_id.starts_with("mode_single_") {
        0
    } else {
        now.saturating_add(seconds)
    }
}
