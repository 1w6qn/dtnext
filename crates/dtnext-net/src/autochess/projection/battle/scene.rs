use super::*;

struct Defense<'a> {
    boards: Vec<SeatBoard<'a>>,
    survivors: Vec<Vec<CharacterBattleStatus>>,
}

impl<'a> Defense<'a> {
    fn read(help: &Value, seats: &[&'a Value]) -> io::Result<Self> {
        let mut defender_boards = Vec::new();
        let mut survivor_status = Vec::new();
        let mut offset = 0;
        for player in list(&help["players"]) {
            let index = number(player, "seat") as usize;
            let mut board = SeatBoard::read(seat_at(seats, index)?, index as u8);
            // The client indexes carry-over statuses by instance id across both deployments.
            offset = board.rebase_instances(offset)?;
            let chars = &board.view["economy"]["characters"];
            let statuses: Vec<_> = list(&player["characters"])
                .filter_map(|status| {
                    let id = status["instanceId"].as_i64()?;
                    (!chars[id.to_string()].is_null()).then(|| CharacterBattleStatus {
                        instance_id: id as i32 + board.instance_offset,
                        hp_ratio: number(status, "hpRatio") as u8,
                        sp_ratio: number(status, "spRatio") as u8,
                        respawn_ratio: number(status, "respawnRatio") as u8,
                    })
                })
                .collect();
            defender_boards.push(board);
            survivor_status.push(statuses);
        }

        Ok(Self {
            boards: defender_boards,
            survivors: survivor_status,
        })
    }

    fn players<'b>(
        &'b self,
        characters: &'b [Vec<CharacterChess<'b>>],
    ) -> Vec<HelpBattlePlayer<'b>> {
        self.boards
            .iter()
            .zip(characters)
            .zip(&self.survivors)
            .map(|((board, characters), statuses)| HelpBattlePlayer {
                deployment: board.deployment(characters),
                character_statuses: statuses,
            })
            .collect()
    }
}

fn escaped_enemies(help: &Value) -> Vec<EscapedEnemy<'_>> {
    list(&help["enemies"])
        .map(|enemy| EscapedEnemy {
            owner_index: number(enemy, "ownerIndex") as u8,
            enemy_id: string(enemy, "enemyId"),
            instance_id: number(enemy, "instanceId") as i32,
            token: enemy["token"] == true,
            special: enemy["special"] == true,
        })
        .collect()
}

struct BossGroups {
    groups: Vec<Vec<u8>>,
    observed_group: usize,
}

impl BossGroups {
    fn read(view: &Value, observed: usize) -> Self {
        let mut groups: Vec<Vec<u8>> = list(&view["groups"])
            .map(|group| {
                list(group)
                    .filter_map(Value::as_u64)
                    .map(|index| index as u8)
                    .collect()
            })
            .collect();
        if groups.is_empty() {
            groups.push(vec![observed as u8]);
        }
        let group_index = groups
            .iter()
            .position(|group| group.contains(&(observed as u8)))
            .unwrap_or_default();

        Self {
            groups,
            observed_group: group_index,
        }
    }

    fn assignments(&self) -> Vec<BossGroup<'_>> {
        self.groups
            .iter()
            .enumerate()
            .map(|(index, players)| BossGroup {
                group: (index + 1) as u8,
                players,
            })
            .collect()
    }

    fn boards<'a>(&self, seats: &[&'a Value], phase: ScenePhase) -> Vec<SeatBoard<'a>> {
        (phase == ScenePhase::BossBattle)
            .then_some(&self.groups[self.observed_group])
            .into_iter()
            .flatten()
            .filter_map(|&index| {
                seats
                    .get(usize::from(index))
                    .map(|seat| SeatBoard::read(*seat, index))
            })
            .collect()
    }

    fn waves<'a>(&self, source: &BattleView<'a>, round: u8) -> Vec<(u8, Vec<EnemyWave<'a>>)> {
        let phase = source.phase;
        let seats = &source.seats;
        let coop = source.coop;
        (phase == ScenePhase::BossBattle)
            .then_some(&self.groups)
            .into_iter()
            .flatten()
            .enumerate()
            .flat_map(|(group_index, seats_in_group)| {
                seats_in_group
                    .iter()
                    .map(move |&index| ((group_index + 1) as u8, index))
            })
            .filter_map(|(group, index)| {
                let seat = seats.get(usize::from(index))?;
                let base = if coop { 2048 * i32::from(index) } else { 0 };
                Some((group, enemy_waves(*seat, round, base)))
            })
            .collect()
    }
}

fn boss_enemies<'a>(waves: &'a [(u8, Vec<EnemyWave<'a>>)]) -> Vec<BossEnemy<'a>> {
    waves
        .iter()
        .flat_map(|(group, waves)| {
            waves.iter().map(|wave| BossEnemy {
                group: *group,
                enemy: wave.battle_enemy(),
            })
        })
        .collect()
}

impl BattleView<'_> {
    fn picks(&self, special: &Value, cooperative_selection: bool) -> Vec<PreparationPick> {
        list(&special["playersQueue"])
            .map(|player| PreparationPick {
                player_index: if self.coop && !cooperative_selection {
                    self.observed as u8
                } else {
                    number(player, "uidIndex") as u8
                },
                choice: player["choice"].as_i64().unwrap_or(-1) as i8,
            })
            .collect()
    }

    fn deadline(&self) -> i64 {
        let Self {
            view,
            phase,
            legacy_season,
            ..
        } = *self;
        if phase == ScenePhase::BossBattle && !legacy_season {
            view["bossForceEndTs"]
                .as_i64()
                .unwrap_or_else(|| number(view, "deadline"))
        } else {
            number(view, "deadline")
        }
    }

    pub(super) fn scene(
        &self,
        phase_only: bool,
        runtime: &[RuntimePlayer],
        preparation: PreparationStatus<'_>,
    ) -> io::Result<Frame> {
        let Self {
            view,
            selected,
            observed,
            phase,
            coop,
            own_view,
            legacy_season,
            ..
        } = *self;
        let round = number(view, "round") as u8;
        let enemy_plan = round_enemies(selected);
        let normal_waves = if phase == ScenePhase::Battle {
            enemy_waves(selected, round, 0)
        } else {
            Vec::new()
        };
        let normal_enemies: Vec<_> = normal_waves.iter().map(EnemyWave::battle_enemy).collect();
        let self_battle = SelfBattle {
            player_index: observed as u8,
            enemies: &normal_enemies,
        };

        let special = if view["specialPreparation"].is_null() {
            &selected["specialPreparation"]
        } else {
            &view["specialPreparation"]
        };
        let cooperative_selection = special["isCoopSelection"] == true;
        let options = preparation_slots(special);

        let choices = self.picks(special, cooperative_selection);
        let special_preparation = SpecialPreparation {
            options: &options,
            players: &choices,
            id: string(special, "spId"),
            deadline: number(special, "finTs"),
            queue_index: special["currQueueIndex"].as_i64().unwrap_or(-1) as i8,
            cooperative: cooperative_selection,
        };

        let help = &view["help"];

        let defense = Defense::read(help, &self.seats)?;
        let defender_boards = &defense.boards;
        let defender_characters: Vec<_> =
            defender_boards.iter().map(SeatBoard::characters).collect();
        let escaped = escaped_enemies(help);
        let defenders = defense.players(&defender_characters);
        let help_battle = HelpBattle {
            escaped_enemies: &escaped,
            players: &defenders,
        };

        let groups = BossGroups::read(view, observed);
        let boss_groups = groups.assignments();
        let boss_id = string(&view["current"], "bossId");
        let team_hp = if coop {
            number(view, "bossTeamHp")
        } else {
            number(own_view, "hp")
        };
        let boss_round = BossRound {
            hidden: !boss_id.is_empty() && boss_id == string(view, "hiddenBossId"),
            boss_id,
            hp: team_hp as i16,
            groups: &boss_groups,
        };

        let boss_boards = groups.boards(&self.seats, phase);
        let boss_characters: Vec<_> = boss_boards.iter().map(SeatBoard::characters).collect();
        let boss_players: Vec<_> = boss_boards
            .iter()
            .zip(&boss_characters)
            .map(|(board, characters)| board.deployment(characters))
            .collect();

        let grouped_waves = groups.waves(self, round);
        let boss_enemies = boss_enemies(&grouped_waves);
        let boss_battle = BossBattle {
            group: (groups.observed_group + 1) as u8,
            hp: view["boss"]["hp"]
                .as_i64()
                .unwrap_or_else(|| number(selected, "bossHp")) as i32,
            enemy_count: boss_enemies
                .iter()
                .map(|enemy| enemy.enemy.instance_ids.len())
                .sum::<usize>()
                .min(i16::MAX as usize) as i16,
            enemies: &boss_enemies,
            players: &boss_players,
        };
        let records: Vec<_> = list(&own_view["bossRecord"])
            .map(|value| BossSettleRecord {
                boss_id: string(value, "bossId"),
                dead: true,
                hidden: value["isHiddenBoss"] == true,
            })
            .collect();
        let settle = SettleStatus {
            success: number(own_view, "gameCode") == 3,
            boss_records: &records,
        };
        let mut preparations: Vec<_> = defender_boards
            .iter()
            .zip(&defender_characters)
            .chain(boss_boards.iter().zip(&boss_characters))
            .map(|(board, characters)| board.preparation(characters, legacy_season))
            .collect();
        if phase != ScenePhase::Loading
            && !preparations
                .iter()
                .any(|detail| detail.player_index == preparation.player_index)
        {
            preparations.push(preparation);
        }
        let global_effects: Vec<_> = list(&view["globalBattleEffects"])
            .filter_map(Value::as_str)
            .map(|id| SpecialEffect { id, parameter: 0 })
            .collect();

        let deadline = self.deadline();
        let scene = SceneStatus {
            observer_index: view["observer"].as_i64().unwrap_or(-1) as i8,
            phase,
            round,
            deadline,
            players: runtime,
            round_enemies: &enemy_plan,
            special_preparation: (phase == ScenePhase::SpecialPreparation && !special.is_null())
                .then_some(&special_preparation),
            preparation: &preparations,
            global_effects: &global_effects,
            legacy_preparation_index: observed as u8,
            boss_round: (!boss_id.is_empty()).then_some(&boss_round),
            self_battle: (phase == ScenePhase::Battle).then_some(&self_battle),
            help_battle: (phase == ScenePhase::HelpBattle && !help.is_null())
                .then_some(&help_battle),
            boss_battle: (phase == ScenePhase::BossBattle).then_some(&boss_battle),
            settle: (phase == ScenePhase::Settle).then_some(&settle),
            ..SceneStatus::default()
        };
        if phase_only {
            return Ok(frame(
                codec::message_id::BATTLE_CHANGE_STATUS_DN,
                scene.encode(legacy_season)?,
            ));
        }

        self.snapshot(&scene)
    }
}
