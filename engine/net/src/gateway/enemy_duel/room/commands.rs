use super::*;

impl Room {
    pub fn message(&mut self, uid: &str, id: u64, battle: bool, message: ClientMessage) {
        let Some(member) = self.members.get(uid) else {
            return;
        };
        let connection = if battle { &member.battle } else { &member.team };
        if !connection
            .as_ref()
            .is_some_and(|(current, _)| *current == id)
        {
            return;
        }
        if battle {
            self.battle_message(uid, message);
        } else {
            self.team_message(uid, message);
        }
    }

    fn team_message(&mut self, uid: &str, message: ClientMessage) {
        match message {
            ClientMessage::TeamLeave => {
                send(&self.members[uid].team, ServerMessage::TeamLeave);
                if self
                    .game
                    .as_ref()
                    .is_some_and(|game| game.phase != Phase::Finish)
                {
                    if let Some(member) = self.members.get_mut(uid) {
                        member.team = None;
                        member.team_lost_at = Some(Instant::now());
                    }
                    self.quit_battle(uid);
                } else {
                    self.remove_member(uid);
                }
                self.broadcast_team();
            }
            ClientMessage::TeamContinue if self.mode.is_room => {
                let returned = self.game.as_ref().map_or(true, |game| {
                    game.phase == Phase::Finish || game.seats.get(uid).is_some_and(|seat| seat.quit)
                });
                if returned {
                    if let Some(member) = self.members.get_mut(uid) {
                        member.battle = None;
                    }
                    self.broadcast_team();
                }
            }
            ClientMessage::TeamStart if self.mode.is_room && self.owner == uid => {
                let available = self.game.is_none();
                let enough = self
                    .members
                    .values()
                    .filter(|member| member.team.is_some())
                    .count()
                    >= self.mode.min_room_players as usize;
                if available && enough && self.close_reason.is_none() {
                    self.start(Instant::now());
                } else {
                    send(
                        &self.members[uid].team,
                        ServerMessage::TeamStart {
                            code: 603,
                            scene: SceneInfo::default(),
                        },
                    );
                }
            }
            ClientMessage::TeamKick { uid: target }
                if self.owner == uid && target != uid && self.game.is_none() =>
            {
                if let Some(member) = self.members.get(&target) {
                    send(&member.team, ServerMessage::Kick(1));
                    self.remove_member(&target);
                    self.broadcast_team();
                }
            }
            ClientMessage::TeamAllowNpc { allow } if self.owner == uid && self.game.is_none() => {
                self.allow_npc = allow;
                self.broadcast_team();
            }
            ClientMessage::TeamNameCard { uid: target } => {
                if let Some(target) = self.members.get(&target) {
                    send(
                        &self.members[uid].team,
                        ServerMessage::NameCard(target.profile.to_string()),
                    );
                }
            }
            _ => {}
        }
    }

    fn battle_message(&mut self, uid: &str, message: ClientMessage) {
        let Some(game) = self.game.as_mut() else {
            return;
        };
        if let ClientMessage::Bet {
            player_id,
            side,
            is_player: false,
            all_in,
        } = &message
        {
            if game.phase == Phase::Bet
                && Instant::now() < game.deadline
                && game.report_npc_wager(
                    &self.mode,
                    uid,
                    player_id,
                    Wager {
                        side: *side,
                        all_in: *all_in,
                    },
                )
            {
                send(&self.members[uid].battle, ServerMessage::BetAck);
                self.broadcast_state();
            }
            return;
        }
        let Some(seat) = game.seats.get_mut(uid) else {
            return;
        };
        let channel = &self.members[uid].battle;
        match message {
            ClientMessage::Ready => {
                seat.ready = true;
                send(channel, ServerMessage::Ready);
            }
            ClientMessage::Quit => {
                send(channel, ServerMessage::Quit);
                self.quit_battle(uid);
            }
            ClientMessage::End => {
                send(channel, ServerMessage::End(0));
            }
            ClientMessage::History { seq } => {
                if game.phase == Phase::Loading {
                    seat.ready = true;
                }
                send(channel, ServerMessage::History(game.steps_from(seq)));
            }
            ClientMessage::Bet {
                player_id,
                side,
                is_player,
                all_in,
            } if game.phase == Phase::Bet
                && !seat.quit
                && is_player
                && (player_id.is_empty() || player_id == uid) =>
            {
                let now = Instant::now();
                let cooldown = Duration::from_millis(self.mode.min_bet_millis.max(0) as u64);
                if now < game.deadline
                    && seat
                        .wager_at
                        .map_or(true, |then| now.duration_since(then) >= cooldown)
                {
                    if let Some(wager) =
                        seat.standing
                            .validate_bet(&self.mode, game.round, Wager { side, all_in })
                    {
                        seat.wager = wager;
                        seat.wager_at = Some(now);
                        seat.wager_ts = wire_now();
                        send(channel, ServerMessage::BetAck);
                        self.broadcast_state();
                    }
                }
            }
            ClientMessage::RoundSettle { side, info, .. }
                if game.phase == Phase::Battle
                    && !seat.quit
                    && (1..=3).contains(&side)
                    && (info.is_empty()
                        || info
                            .split('|')
                            .next()
                            .and_then(|round| round.parse::<u8>().ok())
                            == Some(game.round)) =>
            {
                if seat.result.is_none() {
                    seat.result = Some(side);
                }
                send(channel, ServerMessage::RoundSettleAck);
            }
            ClientMessage::FinalSettle => {
                if game.phase == Phase::Finish || seat.quit {
                    send(channel, ServerMessage::FinalSettle);
                    send(channel, ServerMessage::End(0));
                }
            }
            ClientMessage::Emoji { group, id }
                if !seat.quit
                    && !group.is_empty()
                    && !id.is_empty()
                    && group.len() <= 64
                    && id.len() <= 64
                    && (self.mode.emoticon_themes.is_empty()
                        || self
                            .mode
                            .emoticon_themes
                            .iter()
                            .any(|theme| theme == &group)
                        || group.starts_with("emticon_")) =>
            {
                let now = Instant::now();
                let member = self.members.get_mut(uid).expect("known member");
                let cooldown = Duration::from_millis(self.mode.chat_cooldown_millis.max(0) as u64);
                if member
                    .chat_at
                    .map_or(true, |then| now.duration_since(then) >= cooldown)
                {
                    member.chat_at = Some(now);
                    self.broadcast_battle(ServerMessage::Emoji {
                        uid: uid.to_owned(),
                        group,
                        id,
                    });
                }
            }
            ClientMessage::Action => send(channel, ServerMessage::ActionAck),
            _ => {}
        }
    }

    pub(super) fn quit_battle(&mut self, uid: &str) {
        if self
            .game
            .as_ref()
            .is_some_and(|game| game.phase == Phase::Finish)
        {
            return;
        }
        let Some(seat) = self.game.as_mut().and_then(|game| game.seats.get_mut(uid)) else {
            return;
        };
        if seat.quit {
            return;
        }
        seat.quit = true;
        self.save_receipt(uid, true);
    }
}
