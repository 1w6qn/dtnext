use super::help::{enemy_instance_offset, help_bounties, missed_bounty_value, spawn_ids};
use super::*;

impl Room {
    pub(super) fn start_battle(&mut self, data: &AutoChessData, time: RunTime) -> RuleResult {
        let season = self.template().season(data)?;
        for (index, hp) in std::mem::take(&mut self.pending_protection) {
            if let Some(seat) = self.seats.get_mut(index).filter(|seat| seat.alive()) {
                seat.run.hp = seat.run.hp.saturating_add(hp);
            }
        }
        let mut spawns = Vec::new();
        let mut hp = 0i16;
        let mut boss_hp = 0i32;
        let mut boss_reduce = 0;
        self.boss = None;
        let reconstruct = data.is_legacy() && self.activity() == "act2autochess";
        if !data.is_legacy() {
            for seat in self.seats.iter_mut().filter(|seat| seat.alive()) {
                seat.idle_rounds = if seat.operated {
                    0
                } else {
                    seat.idle_rounds.saturating_add(1)
                };
                if seat.idle_rounds >= IDLE_ROUNDS {
                    seat.idle_exit = true;
                    seat.earns_rewards = false;
                    finish(&mut seat.run, time, 1);
                }
            }
            if self.seats.iter().all(|seat| !seat.alive()) {
                self.finalize(time.phase);
                return Ok(());
            }
        }
        let groups = self.groups();
        let customer = mystery_customer(
            season,
            self.seats
                .iter()
                .filter(|seat| seat.alive())
                .map(|seat| seat.run.effects.directive_band(season, &seat.run.band_id)),
        );
        for (index, seat) in self
            .seats
            .iter_mut()
            .enumerate()
            .filter(|(_, seat)| seat.alive())
        {
            let unspent = seat.run.economy.coin;
            end_preparation(&mut seat.run, season)?;
            apply_mystery_customer(&mut seat.run, customer)?;
            if !data.is_legacy() {
                if let Some(title) = &mut seat.title_history {
                    let discarded = unspent
                        .saturating_sub(seat.run.effects.carried_funds())
                        .max(0);
                    title.regulation.funds_lost =
                        title.regulation.funds_lost.saturating_add(discarded as u64);
                }
            }
            let round = &seat.run.rounds[&seat.run.round];
            if reconstruct && !round.is_boss() {
                seat.reconnect_checkpoint = Some(ReconnectCheckpoint {
                    economy: seat.run.economy.clone(),
                    effects: seat.run.effects.clone(),
                });
            }
            if round.is_boss() {
                // 本服只认定确实帮助队友活到常规领袖战的转血。隐秘回合已重新分配生命。
                if seat.run.boss_record.is_empty() && seat.run.hp > 0 {
                    if let Some(history) = &mut seat.title_history {
                        let record = &mut history.regulation;
                        for (&sender, &amount) in &record.protection_by_seat {
                            if sender != index && amount >= seat.run.hp {
                                record.lifesavers.insert(sender);
                            }
                        }
                    }
                }
                let base_hp = round.boss_health(season, &seat.run.mode_id, "联合领袖生命值无效")?;
                boss_hp = if data.is_legacy() {
                    base_hp
                } else {
                    boss_hp
                        .checked_add(base_hp)
                        .or_internal("联合领袖生命值溢出")?
                };
                // Native BossTurnHpReduceTime controls HP decay, not ordinary combat duration.
                boss_reduce = round.boss_reduce_seconds;
                let group = groups
                    .iter()
                    .position(|group| group.contains(&index))
                    .unwrap_or_default() as i32
                    + 1;
                spawns.extend(spawn_ids(&seat.run, index).map(|(id, _, _)| (id, group)));
                hp = hp.saturating_add(seat.run.hp as i16);
            }
            seat.run.phase = Phase::Battle;
            seat.ready = false;
        }
        if boss_hp > 0 {
            self.boss_started_at = time.phase;
            self.boss = Some(BossSimulation::opening(
                boss_hp,
                hp,
                boss_reduce,
                spawns,
                Some(&groups),
            )?);
        }
        self.phase = RoomPhase::Battle;
        self.deadline = if self.boss.is_some() {
            0
        } else {
            time.phase.saturating_add(self.battle_seconds(data))
        };
        if self.boss.as_ref().is_some_and(BossSimulation::finished) {
            return self.finish_boss(data, time);
        }
        Ok(())
    }

    fn battle_seconds(&self, data: &AutoChessData) -> i64 {
        self.active_round()
            .and_then(|round| {
                self.combat_limits.get(&round).copied().or_else(|| {
                    let run = self.template();
                    if !run.is_regulation() {
                        return None;
                    }
                    run.rounds.get(&round)?.regulation_battle_seconds(round)
                })
            })
            .unwrap_or_else(|| data.match_seconds())
    }

    pub(super) fn groups(&self) -> Vec<Vec<usize>> {
        active_seats(&self.seats)
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
            .chunks(2)
            .map(<[usize]>::to_vec)
            .collect()
    }

    pub(super) fn advance_if_reported(&mut self, data: &AutoChessData, time: RunTime) -> RuleResult {
        match self.phase {
            RoomPhase::Battle if self.boss.is_none() => {
                if active_seats(&self.seats).all(|(_, seat)| seat.report.is_some()) {
                    self.end_self_battle(data, time)?;
                }
            }
            RoomPhase::HelpBattle => {
                // 部署顺序决定联防实例号和战报优先级，退出只解除等待，不移除部署或已收战报。
                let help = self.help.as_ref().expect("help phase has state");
                if help
                    .defenders
                    .iter()
                    .all(|&index| !self.seats[index].alive() || help.done(index))
                {
                    self.end_help(data, time)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn end_self_battle(&mut self, data: &AutoChessData, time: RunTime) -> RuleResult {
        let mut enemies = Vec::new();
        let mut defenders = Vec::new();
        for (index, seat) in self
            .seats
            .iter_mut()
            .enumerate()
            .filter(|(_, seat)| seat.alive())
        {
            seat.reconnect_checkpoint = None;
            let spawns: Vec<_> = spawn_ids(&seat.run, index).collect();
            let mut wave = Vec::new();
            if let Some(report) = &seat.report {
                wave.extend(report.escaped.iter().map(|&id| (id, false)));
                // 序号包含普通漏怪和宝箱，按升序插入衍生敌人后才能排除宝箱。
                let mut tokens = report.tokens.clone();
                tokens.sort_by_key(|id| (id >> 8) & 255);
                for id in tokens {
                    let position = ((id >> 8) & 255) as usize - 1;
                    wave.insert(position.min(wave.len()), (id, true));
                }
            } else {
                wave.extend(spawns.iter().map(|&(_, id, _)| (id, false)));
            }
            let before = enemies.len();
            for (id, token) in wave {
                if token {
                    enemies.push(HelpEnemy {
                        owner_index: index,
                        instance_id: id,
                        enemy_id: String::new(),
                        token,
                        special: false,
                    });
                } else if let Some(&(instance_id, _, enemy)) = spawns.get((id - 1) as usize) {
                    if !enemy.is_treasure() {
                        enemies.push(HelpEnemy {
                            owner_index: index,
                            instance_id,
                            enemy_id: enemy.enemy_key.clone(),
                            token,
                            special: matches!(enemy.enemy_type, 4 | 5),
                        });
                    }
                }
            }
            if enemies.len() == before
                && seat
                    .report
                    .as_ref()
                    .is_some_and(|report| !report.scene_lost)
            {
                defenders.push(index);
            }
        }
        if enemies.is_empty() || defenders.is_empty() {
            return self.end_round(data, time, &enemies);
        }
        if !data.is_legacy() {
            use rand::seq::SliceRandom;
            let round = self.seats[defenders[0]].run.round;
            let mut owners: Vec<_> = enemies.iter().map(|enemy| enemy.owner_index).collect();
            owners.shuffle(&mut StdRng::seed_from_u64(self.seed ^ u64::from(round)));
            let mut waves: Vec<VecDeque<HelpEnemy>> =
                (0..self.seats.len()).map(|_| VecDeque::new()).collect();
            for enemy in enemies {
                waves[enemy.owner_index].push_back(enemy);
            }
            enemies = owners
                .into_iter()
                .map(|owner| waves[owner].pop_front().expect("counted wave"))
                .collect();
        }
        defenders.sort_by_key(|&index| {
            let seat = &self.seats[index];
            let standing = seat.report.as_ref().map_or(0, |report| {
                report
                    .characters
                    .iter()
                    .filter(|status| int(status, "hpRatio") > 0)
                    .count()
            });
            (
                std::cmp::Reverse(seat.run.economy.deployment_count()),
                std::cmp::Reverse(standing),
                index,
            )
        });
        defenders.truncate(2);
        // The client places the second deployment on the side facing the incoming wave.
        defenders.reverse();
        self.help = Some(HelpRound {
            defenders,
            enemies,
            reports: BTreeMap::new(),
            scene_lost: BTreeSet::new(),
            kill_totals: BTreeMap::new(),
            bounty_kills: BTreeMap::new(),
        });
        self.phase = RoomPhase::HelpBattle;
        self.deadline = time.phase.saturating_add(self.battle_seconds(data));
        Ok(())
    }

    // fromRejoin 是新 Unity 场景的恢复握手，不是战报，也不是 TCP 短线重连。
    pub(super) fn recover_scene(
        &mut self,
        index: usize,
        data: &AutoChessData,
        time: RunTime,
        action: &str,
        args: &Value,
    ) -> RuleResult<bool> {
        let seat = &mut self.seats[index];
        let round = int(args, "round");
        if !seat.alive() || round < i64::from(seat.run.round) {
            return Ok(false);
        }
        RuleError::reject_if(round != i64::from(seat.run.round), "盟约重连回合不匹配")?;
        match (action, self.phase) {
            ("selfBattleFinish", RoomPhase::Battle) if self.boss.is_none() => {
                if let Some(report) = &seat.report {
                    if report.scene_lost || seat.waiting_after_self_report {
                        return Ok(false);
                    }
                    seat.waiting_after_self_report = true;
                    return Ok(true);
                }
                if let Some(checkpoint) = seat.reconnect_checkpoint.take() {
                    seat.run.economy = checkpoint.economy;
                    seat.run.effects = checkpoint.effects;
                }
                seat.report = Some(RoundReport {
                    escaped: spawn_ids(&seat.run, index)
                        .filter(|(_, _, enemy)| !enemy.is_treasure())
                        .map(|(_, id, _)| id)
                        .collect(),
                    characters: Vec::new(),
                    tokens: Vec::new(),
                    scene_lost: true,
                });
            }
            ("helpBattleFinish", RoomPhase::HelpBattle) => {
                let help = self.help.as_mut().expect("help phase has state");
                if !help.defenders.contains(&index) || !help.scene_lost.insert(index) {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
        self.advance_if_reported(data, time)?;
        Ok(true)
    }

    pub(super) fn end_help(&mut self, data: &AutoChessData, time: RunTime) -> RuleResult {
        let help = self
            .help
            .take()
            .or_internal("missing AutoChess help battle")?;
        let report = help.defenders.iter().rev().find_map(|defender| {
            help.reports
                .get(defender)
                .map(|escaped| (defender, escaped))
        });
        if let Some((reporter, _)) = report {
            if let Some(totals) = help.kill_totals.get(reporter) {
                for (&index, &kills) in totals {
                    if let Some(history) = &mut self.seats[index].title_history {
                        history.regulation.help_kills =
                            history.regulation.help_kills.saturating_add(kills);
                    }
                }
            }
        }
        if let Some(kills) = report.and_then(|(reporter, _)| help.bounty_kills.get(reporter)) {
            let mut coins = BTreeMap::<usize, i32>::new();
            for (id, coin) in help_bounties(&self.seats) {
                if let Some(&killer) = kills.get(&id) {
                    *coins.entry(killer).or_default() += coin;
                }
            }
            for (killer, coin) in coins {
                if self.seats[killer].alive() {
                    self.seats[killer].run.effects.credit_next_round(coin)?;
                }
            }
        }
        let escaped = help
            .enemies
            .into_iter()
            .filter(|enemy| report.is_none_or(|(_, ids)| ids.contains(&enemy.instance_id)))
            .collect::<Vec<_>>();
        self.end_round(data, time, &escaped)
    }

    fn end_round(
        &mut self,
        data: &AutoChessData,
        time: RunTime,
        enemies: &[HelpEnemy],
    ) -> RuleResult {
        let season = self.template().season(data)?;
        let cap = int(&season["constData"], "costPlayerHpLimit");
        for (index, seat) in self
            .seats
            .iter_mut()
            .enumerate()
            .filter(|(_, seat)| seat.alive())
        {
            let escaped: BTreeSet<_> = enemies
                .iter()
                .filter(|enemy| enemy.owner_index == index)
                .map(|enemy| enemy.instance_id)
                .collect();
            let count = escaped.len() as i64;
            seat.run
                .effects
                .finish_battle(season, &mut seat.run.economy)?;
            let previous_hp = seat.run.hp;
            seat.run.charge_round(count.min(cap.max(1)));
            if let Some(history) = &mut seat.title_history {
                let loss = u64::try_from(previous_hp - seat.run.hp).unwrap_or(0);
                history.lp_lost = history.lp_lost.saturating_add(loss);
                if !data.is_legacy() {
                    let missed_bounty_value = missed_bounty_value(
                        season,
                        &seat.run,
                        index,
                        &escaped,
                        &history.regulation.selected_bounties,
                    );
                    history.regulation.funds_lost = history
                        .regulation
                        .funds_lost
                        .saturating_add(missed_bounty_value);
                }
            }
            if seat.run.hp == 0 {
                finish(&mut seat.run, time, 2);
            } else {
                seat.run.next_round()?;
            }
        }
        self.prepare_round(data, time.phase)
    }

    pub(super) fn use_protection(
        &mut self,
        index: usize,
        data: &AutoChessData,
        season: &Value,
        args: &Value,
    ) -> RuleResult {
        let hp = self.seats[index].run.hp;
        let (recipient, target_hp) = active_seats(&self.seats)
            .filter(|(_, seat)| seat.run.hp < hp)
            .map(|(index, seat)| (index, seat.run.hp))
            .min_by_key(|&(index, hp)| (hp, index))
            .or_bad_request("卫戍协议献身护卫没有可援护的席位")?;
        let (target_type, params) = skill_target(args)?;
        let run = &mut self.seats[index].run;
        let (context, effects, economy) = run.effect_parts(data, season);
        let difference = hp - target_hp;
        effects.use_protection_skill(&context, economy, target_type, &params, difference)?;
        run.hp = target_hp;
        let pending = self.pending_protection.entry(recipient).or_default();
        *pending = pending.saturating_add(difference);
        if !data.is_legacy() {
            if let Some(history) = &mut self.seats[recipient].title_history {
                let amount = history
                    .regulation
                    .protection_by_seat
                    .entry(index)
                    .or_default();
                *amount = amount.saturating_add(difference);
            }
        }
        Ok(())
    }

    pub(super) fn finish_boss(&mut self, data: &AutoChessData, time: RunTime) -> RuleResult {
        let season = self.template().season(data)?;
        let boss = self
            .boss
            .as_ref()
            .or_internal("缺少卫戍协议联合领袖战状态")?;
        let victory = boss.hp == 0;
        let hp = i64::from(boss.team_hp);
        let live = active_seats(&self.seats);
        let mut layers = 0;
        let mut first = None;
        let mut shares = 0;
        for (_, seat) in live {
            first.get_or_insert(&seat.run);
            layers += i64::from(super::super::super::effects::active_bond_layers(&seat.run.economy));
            shares += 1;
        }
        let hidden =
            victory && first.is_some_and(|run| can_enter_hidden(run, season, true, layers, hp));
        let mut position = 0;
        for (index, seat) in self
            .seats
            .iter_mut()
            .enumerate()
            .filter(|(_, seat)| seat.alive())
        {
            if let Some(history) = &mut seat.title_history {
                history.boss_damage = history
                    .boss_damage
                    .saturating_add(boss.damage_by_seat(index as u8));
                if !data.is_legacy() {
                    let max_hp = boss.initial_hp.max(0) as u64;
                    history.regulation.boss_max_hp =
                        history.regulation.boss_max_hp.saturating_add(max_hp);
                }
            }
            credit_boss_treasures(&mut seat.run, boss, enemy_instance_offset(index))?;
            seat.run
                .effects
                .finish_battle(season, &mut seat.run.economy)?;
            if victory {
                let hidden = seat.run.rounds[&seat.run.round].boss_id != seat.run.boss_id;
                seat.run.record_boss_win(hidden);
            }
            if hidden {
                seat.run.round += 1;
                seat.run.hp = hp / shares + i64::from(position < hp % shares);
                position += 1;
            } else {
                finish_after_boss(&mut seat.run, time, 2);
            }
        }
        if hidden {
            self.prepare_round(data, time.phase)?;
        } else {
            self.finalize(time.phase);
        }
        Ok(())
    }
}
