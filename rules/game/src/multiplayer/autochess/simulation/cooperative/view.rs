use super::*;

impl Room {
    pub fn view(&self, index: usize, team: bool, data: &AutoChessData) -> Value {
        self.view_observing(index, team, data, None)
    }

    pub(super) fn resolve_observer(&self, index: usize, requested: Option<usize>) -> Option<usize> {
        let target = requested?;
        let boss = self
            .boss
            .as_ref()
            .filter(|_| self.phase == RoomPhase::Battle);
        let group = boss.and_then(|battle| battle.group_of(index));
        let available = |seat: usize| {
            seat != index
                && self.seats.get(seat).is_some_and(Seat::alive)
                && (group.is_none() || boss.and_then(|battle| battle.group_of(seat)) == group)
        };
        if available(target) {
            Some(target)
        } else if self.seats[index].alive() {
            None
        } else {
            (0..self.seats.len()).find(|&seat| available(seat))
        }
    }

    pub(super) fn view_observing(
        &self,
        index: usize,
        team: bool,
        data: &AutoChessData,
        observer: Option<usize>,
    ) -> Value {
        let observer = self.resolve_observer(index, observer);
        let seat = &self.seats[index];
        let selected = observer.unwrap_or(index);
        let own = &seat.run;
        let mut view = own.view(team, data);
        // 全员退场时仍保留场景到达的最后一轮，个人战绩由各席独立投影。
        let view_round = self
            .seats
            .iter()
            .map(|seat| seat.run.round)
            .max()
            .unwrap_or(own.round);
        let phase = serde_json::to_value(self.phase).expect("room phase");
        if team && self.phase.is_lobby() {
            view["scene"] = json!({});
        }
        view["phase"] = phase;
        let own_scene_lost = !team
            && observer.is_none()
            && match self.phase {
                RoomPhase::Battle if self.boss.is_none() => {
                    seat.waiting_after_self_report
                        || seat.report.as_ref().is_some_and(|r| r.scene_lost)
                }
                RoomPhase::HelpBattle => {
                    seat.report.as_ref().is_some_and(|r| r.scene_lost)
                        || self
                            .help
                            .as_ref()
                            .is_some_and(|help| help.scene_lost.contains(&index))
                }
                _ => false,
            };
        if own_scene_lost {
            view["sceneLost"] = json!(true);
        }
        view["deadline"] = json!(self.deadline);
        if !team
            && self.phase == RoomPhase::Battle
            && own.is_regulation()
            && self.boss.is_some()
            && self.boss_started_at > 0
        {
            let normal_end = self.boss_started_at.saturating_add(REGULATION_BOSS_SECONDS);
            if let Some(end) = boss_force_end_ts(data, &own.mode_id, view_round, normal_end) {
                view["bossForceEndTs"] = json!(end);
            }
        }
        view["round"] = json!(view_round);
        view["current"] = json!(own.rounds.get(&view_round));
        view["seat"] = json!(index);
        view["ownerUid"] = json!(self.owner_uid);
        view["matchFlag"] = json!(self.match_open);
        view["modeRange"] = json!(self.match_range);
        view["revision"] = json!(self.revision);
        view["cooperative"] = json!(true);
        if !team && !self.delivered_beacon_gifts.is_empty() {
            let gifts: Vec<_> = self
                .delivered_beacon_gifts
                .iter()
                .filter(|gift| gift.recipient == Some(index))
                .collect();
            if !gifts.is_empty() {
                view["beaconGifts"] = json!(gifts);
            }
        }
        let current = &self.seats[self.strategy_cursor.min(self.seats.len() - 1)];
        view["strategyUid"] = json!(current.run.uid);
        view["strategyCanSkip"] = json!(
            !current.passed_strategy
                && self
                    .next_strategy()
                    .is_some_and(|next| next != self.strategy_cursor)
        );
        view["observer"] = json!(observer.map_or(-1, |index| index as i32));
        view["economy"] = json!(self.seats[selected].run.economy);
        view["observationSeat"] = json!(selected);
        if !seat.alive() {
            // 已出局的观战者可能未参与后续机变，全场效果以存活席为准。
            if let Some(active) = self.seats.iter().find(|seat| seat.alive()) {
                view["globalBattleEffects"] = json!(active.run.effects.global_battle_effects());
            }
        }
        view["specialPreparation"] = json!(self
            .special_queue
            .as_ref()
            .or(self.seats[selected].run.special_preparation.as_ref()));
        view["seats"] = json!(self
            .seats
            .iter()
            .enumerate()
            .map(|(seat_index, seat)| {
                let mut player = seat.run.view(false, data);
                if seat_index != index {
                    player["selfChoice"] = Value::Null;
                }
                player["ready"] = json!(seat.ready);
                player["finished"] = json!(!seat.alive());
                player["reported"] = json!(seat.report.is_some());
                player["bossDamage"] = json!(self.boss.as_ref().map_or(0, |boss| boss
                    .damage_by_seat(seat_index as u8)
                    .min(i32::MAX as u64)));
                player["helpReported"] =
                    json!(self.help.as_ref().is_some_and(|help| help.done(seat_index)));
                player["trophy"] = json!(seat.trophy);
                player["passedStrategy"] = json!(seat.passed_strategy);
                player
            })
            .collect::<Vec<_>>());
        // 常规领袖休整还没有战斗实例，隐秘休整则需保留上一战历史补帧。
        if matches!(
            self.phase,
            RoomPhase::Preparation | RoomPhase::SpecialPreparation
        ) && own.rounds.get(&view_round).is_some_and(Round::is_boss)
        {
            let hp = active_seats(&self.seats)
                .map(|(i, seat)| {
                    seat.run
                        .hp
                        .saturating_add(self.pending_protection.get(&i).copied().unwrap_or(0))
                })
                .sum::<i64>();
            view["bossTeamHp"] = json!(hp);
        } else if let Some(boss) = &self.boss {
            view["bossTeamHp"] = json!(boss.team_hp);
        }
        view["boss"] = self
            .boss
            .as_ref()
            .map(|boss| {
                json!({
                    "history":boss.history_for(index as u8), "lastSavedStep":boss.last_saved_step(),
                    "hp":boss.initial_hp,
                })
            })
            .unwrap_or(Value::Null);
        // 领袖开战后，退出席仍属于原始部署，不能重排其他席位的组号和敌波归属。
        view["groups"] = match self
            .boss
            .as_ref()
            .filter(|_| self.phase == RoomPhase::Battle)
        {
            Some(boss) => json!(boss.deployment_groups()),
            None => json!(self.groups()),
        };
        if let Some(help) = self.help.as_ref() {
            let players = help
                .defenders
                .iter()
                .map(|&index| json!({
                    "seat": index,
                    "characters": self.seats[index].report.as_ref().map(|report| &report.characters),
                }))
                .collect::<Vec<_>>();
            view["help"] = json!({
                "players": players,
                "enemies": help.enemies,
            });
        }
        view
    }
}

pub(super) fn observation(args: &Value) -> Option<usize> {
    args["observer"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
}
