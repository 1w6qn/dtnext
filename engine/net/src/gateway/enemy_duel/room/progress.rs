use super::*;

impl Room {
    pub(super) fn start(&mut self, now: Instant) {
        let mut seats: BTreeMap<_, _> = self
            .members
            .iter_mut()
            .map(|(uid, member)| {
                member.scene_token = random_token();
                member.battle = None;
                member.battle_lost_at = None;
                (uid.clone(), Seat::new(&self.mode, false))
            })
            .collect();
        if self.allow_npc || !self.mode.is_room {
            let missing = (self.mode.max_players as usize).saturating_sub(seats.len());
            for npc in self.mode.npc_ids.iter().take(missing) {
                seats.insert(npc.clone(), Seat::new(&self.mode, true));
            }
        }
        self.game = Some(Game {
            id: random_token(),
            stage_seed: (OsRng.next_u32()).max(1),
            created: wire_now(),
            phase: Phase::Loading,
            deadline: now + seconds(self.mode.loading_seconds),
            expires: now + Duration::from_secs(self.mode.stage_seconds as u64),
            round: 0,
            round_seed: 0,
            seeds: Vec::new(),
            sides: Vec::new(),
            seats,
            index: 0,
        });
        if self.mode.is_room {
            for (uid, member) in &self.members {
                send(
                    &member.team,
                    ServerMessage::TeamStart {
                        code: 0,
                        scene: self.scene_info(uid),
                    },
                );
            }
        }
        self.broadcast_team();
    }

    pub(super) fn broadcast_battle(&self, message: ServerMessage) {
        for member in self.members.values() {
            send(&member.battle, message.clone());
        }
    }

    pub fn refresh_stage(&mut self, now: i64) {
        if self.game.is_some() || self.close_reason.is_some() {
            return;
        }
        let Some(stage) = self.mode.stage_at(now) else {
            self.close(2);
            return;
        };
        if stage != self.mode.stage_id {
            self.mode.stage_id = stage.to_owned();
            self.broadcast_team();
        }
        self.mode.stage_selected_at = now;
    }

    pub fn tick(&mut self, now: Instant) {
        self.receipts.retain(|(scene, uid), receipt| {
            if receipt.expires > now || receipt.retry.is_none() {
                return true;
            }
            tracing::warn!(scene, uid, "EnemyDuel outcome expired without shard confirmation");
            false
        });
        if self.close_reason.is_some() {
            return;
        }
        if self.game.is_none() {
            if self.mode.is_room {
                let reconnect = seconds(self.mode.room_reconnect_seconds);
                let count = self.members.len();
                self.members.retain(|_, member| {
                    member.team.is_some()
                        || member
                            .team_lost_at
                            .map_or(now < member.reserve_until, |then| {
                                now.duration_since(then) < reconnect
                            })
                });
                if !self.members.contains_key(&self.owner) {
                    if let Some((uid, _)) =
                        self.members.iter().min_by_key(|(_, member)| member.joined)
                    {
                        self.owner = uid.clone();
                    }
                }
                if self.members.len() != count {
                    self.broadcast_team();
                }
                if now >= self.deadline {
                    self.close(2);
                }
            } else if !self.members.is_empty() {
                let full = self.members.len() >= self.mode.max_players as usize;
                let wait = seconds(self.mode.match_seconds.min(15));
                if full || now.duration_since(self.matching_at) >= wait {
                    self.start(now);
                }
            }
            return;
        }
        let grace = seconds(self.mode.reconnect_seconds);
        let disconnected: Vec<_> = self
            .members
            .iter()
            .filter(|(_, member)| {
                member
                    .battle_lost_at
                    .is_some_and(|then| now.duration_since(then) >= grace)
            })
            .map(|(uid, _)| uid.clone())
            .collect();
        for uid in disconnected {
            if let Some(member) = self.members.get_mut(&uid) {
                member.battle_lost_at = None;
            }
            self.quit_battle(&uid);
        }
        let game = self.game.as_mut().expect("known scene");
        if matches!(game.phase, Phase::Entry | Phase::Battle) {
            let step = game.next_step();
            self.broadcast_battle(ServerMessage::Step(step));
        }
        let game = self.game.as_mut().expect("known scene");
        match game.phase {
            Phase::Loading => {
                let ready = game.seats.values().all(|seat| seat.ready || seat.quit);
                if ready || now >= game.deadline {
                    for seat in game.seats.values_mut() {
                        seat.quit |= !seat.entered;
                    }
                    if game.seats.values().all(|seat| seat.npc || seat.quit) {
                        self.close(2);
                    } else {
                        game.enter(&self.mode, now);
                        self.broadcast_state();
                    }
                }
            }
            Phase::Entry if now >= game.deadline => {
                game.phase = Phase::Bet;
                let specific = self
                    .mode
                    .round_select_seconds
                    .get(game.round as usize)
                    .copied()
                    .unwrap_or(0);
                let delay = if specific > 0 {
                    specific
                } else {
                    self.mode.select_seconds
                };
                game.deadline = now + seconds(delay);
                self.broadcast_state();
            }
            Phase::Bet if now >= game.deadline => {
                game.phase = Phase::Battle;
                game.deadline = now + seconds(self.mode.battle_seconds);
                game.prepare_wagers(&self.mode);
                self.broadcast_state();
            }
            Phase::Battle => {
                let result = game.reported_result(now >= game.deadline);
                if let Some(result) = result {
                    game.phase = Phase::Settle;
                    game.deadline = now + seconds(self.mode.rank_seconds);
                    game.settle(&self.mode, result);
                    self.broadcast_state();
                }
            }
            Phase::Settle if now >= game.deadline => {
                let living = game
                    .seats
                    .values()
                    .filter(|seat| {
                        !seat.quit
                            && seat.standing.funds > 0
                            && (self.mode.kind != ModeKind::Stand
                                || !self.mode.is_room
                                || !seat.npc)
                    })
                    .count();
                let no_viewers = !game.seats.values().any(|seat| !seat.npc && !seat.quit);
                let stop = if self.mode.kind == ModeKind::Stand {
                    living <= 1
                } else {
                    living == 0
                };
                if stop
                    || no_viewers
                    || game.round as i64 + 1 >= self.mode.max_rounds
                    || now >= game.expires
                {
                    self.finish(now);
                } else {
                    game.round += 1;
                    game.enter(&self.mode, now);
                    self.broadcast_state();
                }
            }
            Phase::Finish if now >= game.deadline => {
                self.broadcast_battle(ServerMessage::End(0));
                if self.mode.is_room {
                    self.game = None;
                    self.deadline = now + seconds(self.mode.room_restart_wait_seconds);
                    for member in self.members.values_mut() {
                        member.battle = None;
                    }
                    self.broadcast_team();
                } else {
                    self.close(3);
                }
            }
            _ => {}
        }
    }

    pub(super) fn broadcast_state(&self) {
        if let Some(game) = &self.game {
            for (uid, member) in &self.members {
                send(
                    &member.battle,
                    ServerMessage::ClientState(
                        game.client_state(uid, self.mode.select_final_seconds),
                    ),
                );
            }
        }
    }

    fn finish(&mut self, now: Instant) {
        let game = self.game.as_mut().expect("known scene");
        game.phase = Phase::Finish;
        game.deadline = now
            + seconds(if self.mode.is_room {
                self.mode.room_finish_wait_seconds
            } else {
                self.mode.settle_seconds
            });
        let users: Vec<_> = game
            .seats
            .iter()
            .filter(|(_, seat)| !seat.npc && !seat.quit && seat.entered)
            .map(|(uid, _)| uid.clone())
            .collect();
        for uid in users {
            self.save_receipt(&uid, false);
        }
        self.broadcast_state();
        self.broadcast_team();
    }

    fn close(&mut self, reason: u8) {
        self.close_reason = Some(reason);
        for member in self.members.values_mut() {
            send(&member.team, ServerMessage::Kick(reason));
            member.team = None;
            member.battle = None;
        }
    }
}
