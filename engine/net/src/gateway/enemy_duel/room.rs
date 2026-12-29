use std::collections::BTreeMap;
use std::time::Duration;

pub(super) use dtnext_config::clock::wall_seconds as wire_now;
use dtnext_match::random_token;
use dtnext_rules::enemy_duel::live::{Standing, Wager};
use dtnext_rules::enemy_duel::{Mode, ModeKind};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::codec::{
    Bet, ClientMessage, ClientState, Entry, Join, Leader, SceneInfo, ScenePlayer, ServerMessage,
    Step, TeamPlayer, TeamStatus,
};

type Sender = mpsc::Sender<ServerMessage>;

pub(super) struct Outcome {
    pub room_id: String,
    pub scene_id: String,
    pub uid: String,
    pub data: Value,
}

pub(super) struct Room {
    pub id: String,
    pub mode: Mode,
    pub owner: String,
    pub members: BTreeMap<String, Member>,
    address: String,
    deadline: Instant,
    allow_npc: bool,
    game: Option<Game>,
    receipts: BTreeMap<(String, String), Receipt>,
    matching_at: Instant,
    close_reason: Option<u8>,
}

struct Receipt {
    data: Value,
    retry: Option<Instant>,
    expires: Instant,
}

pub(super) struct Member {
    profile: Value,
    token: String,
    scene_token: String,
    joined: u64,
    reserve_until: Instant,
    team: Option<(u64, Sender)>,
    battle: Option<(u64, Sender)>,
    team_lost_at: Option<Instant>,
    battle_lost_at: Option<Instant>,
    chat_at: Option<Instant>,
}

impl Member {
    fn player(&self, uid: &str, shield: bool) -> ScenePlayer {
        let avatar = &self.profile["avatar"];
        ScenePlayer {
            uid: uid.to_owned(),
            avatar_id: str_field(avatar, "id"),
            avatar_type: str_field(avatar, "type"),
            nickname: str_field(&self.profile, "nickName"),
            secretary: str_field(&self.profile, "secretary"),
            secretary_skin: str_field(&self.profile, "secretarySkinId"),
            secretary_skin_sp: self.profile["secretarySkinSp"] == true,
            have_shield: shield,
        }
    }
}

struct Game {
    id: String,
    stage_seed: u32,
    created: u64,
    phase: Phase,
    deadline: Instant,
    expires: Instant,
    round: u8,
    round_seed: u32,
    seeds: Vec<u32>,
    sides: Vec<u8>,
    seats: BTreeMap<String, Seat>,
    index: u32,
}

struct Seat {
    standing: Standing,
    ready: bool,
    npc: bool,
    entered: bool,
    quit: bool,
    wager: Wager,
    wager_at: Option<Instant>,
    npc_wagers: BTreeMap<String, Wager>,
    wager_ts: u64,
    result: Option<u8>,
    choices: Vec<u8>,
    forced_all_in_win: bool,
    all_in_eliminated: bool,
}

impl Seat {
    fn new(mode: &Mode, npc: bool) -> Self {
        Self {
            standing: Standing::new(mode),
            ready: npc,
            npc,
            entered: npc,
            quit: false,
            wager: Wager::default(),
            wager_at: None,
            npc_wagers: BTreeMap::new(),
            wager_ts: 0,
            result: None,
            choices: Vec::new(),
            forced_all_in_win: false,
            all_in_eliminated: false,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Loading,
    Entry,
    Bet,
    Battle,
    Settle,
    Finish,
}

impl Room {
    pub fn new(id: String, owner: String, mode: Mode, address: String) -> Self {
        let now = Instant::now();
        let deadline = now
            + seconds(if mode.is_room {
                mode.room_seconds
            } else {
                mode.match_seconds
            });
        Self {
            id,
            owner,
            mode,
            address,
            deadline,
            allow_npc: false,
            members: BTreeMap::new(),
            game: None,
            receipts: BTreeMap::new(),
            matching_at: now,
            close_reason: None,
        }
    }

    pub fn add_member(&mut self, uid: &str, profile: Value) {
        self.members
            .entry(uid.to_owned())
            .or_insert_with(|| Member {
                profile,
                token: random_token(),
                scene_token: random_token(),
                joined: wire_now(),
                reserve_until: Instant::now() + seconds(self.mode.room_reserve_seconds),
                team: None,
                battle: None,
                team_lost_at: None,
                battle_lost_at: None,
                chat_at: None,
            });
    }

    pub fn remove_member(&mut self, uid: &str) {
        self.members.remove(uid);
        if self.owner == uid {
            if let Some((owner, _)) = self.members.iter().min_by_key(|(_, member)| member.joined) {
                self.owner = owner.clone();
            }
        }
    }

    pub fn accepts_match(&self) -> bool {
        !self.closed() && self.game.is_none() && self.members.len() < self.mode.max_players as usize
    }

    pub fn contains_active(&self, uid: &str) -> bool {
        self.close_reason.is_none()
            && self.members.contains_key(uid)
            && self.game.as_ref().map_or(true, |game| {
                game.phase != Phase::Finish && game.seats.get(uid).is_some_and(|seat| !seat.quit)
                    || self.mode.is_room
            })
    }

    pub fn closed(&self) -> bool {
        self.close_reason.is_some() || self.members.is_empty()
    }

    pub fn can_remove(&self) -> bool {
        self.closed() && self.receipts.is_empty()
    }

    pub fn has_scene(&self) -> bool {
        self.game.is_some()
    }

    pub fn scene_id(&self) -> Option<&str> {
        self.game.as_ref().map(|game| game.id.as_str())
    }

    pub fn valid_scene_member(&self, uid: &str) -> bool {
        self.close_reason.is_none()
            && self
                .game
                .as_ref()
                .and_then(|game| game.seats.get(uid))
                .is_some_and(|seat| !seat.npc && !seat.quit)
    }

    pub fn team_info(&self, uid: &str) -> Value {
        let Some(member) = self.members.get(uid) else {
            return Value::Null;
        };
        json!({"teamId":self.id,"serverAddress":self.address,"serverToken":member.token,"modeId":self.mode.mode_id})
    }

    fn scene_info(&self, uid: &str) -> SceneInfo {
        match (self.game.as_ref(), self.members.get(uid)) {
            (Some(game), Some(member)) => SceneInfo {
                scene_id: game.id.clone(),
                address: self.address.clone(),
                token: member.scene_token.clone(),
            },
            _ => SceneInfo::default(),
        }
    }

    fn team_status(&self, uid: &str) -> TeamStatus {
        let players = self
            .members
            .iter()
            .map(|(uid, member)| {
                let player = member.player(uid, false);
                TeamPlayer {
                    uid: uid.clone(),
                    nickname: player.nickname,
                    avatar_type: player.avatar_type,
                    avatar_id: player.avatar_id,
                    secretary: player.secretary,
                    secretary_skin: player.secretary_skin,
                    secretary_skin_sp: player.secretary_skin_sp,
                    state: if member.battle.is_some() { 2 } else { 1 },
                    conn_leave: member.team_lost_at.is_some(),
                    join_ts: member.joined,
                }
            })
            .collect();
        let (state, deadline, npc_ids) = match &self.game {
            Some(game) => (
                if game.phase == Phase::Finish { 4 } else { 3 },
                game.deadline,
                game.npcs(),
            ),
            None => (1, self.deadline, Vec::new()),
        };
        TeamStatus {
            state,
            owner: self.owner.clone(),
            end_ts: wire_deadline(deadline),
            stage_id: self.mode.stage_id.clone(),
            mode_id: self.mode.mode_id.clone(),
            players,
            npc_ids,
            scene: self.scene_info(uid),
            allow_npc: self.allow_npc,
        }
    }

    pub fn broadcast_team(&self) {
        for (uid, member) in &self.members {
            send(
                &member.team,
                ServerMessage::TeamStatus(self.team_status(uid)),
            );
        }
    }

    pub fn attach_team(&mut self, uid: &str, token: &str, id: u64, tx: Sender) -> bool {
        if self.close_reason.is_some() {
            return false;
        }
        let Some(member) = self.members.get_mut(uid) else {
            return false;
        };
        if member.token != token {
            return false;
        }
        member.team = Some((id, tx));
        member.team_lost_at = None;
        send(
            &member.team,
            ServerMessage::TeamJoin {
                code: 0,
                reason: String::new(),
                time: wire_now(),
            },
        );
        self.broadcast_team();
        true
    }

    pub fn attach_scene(
        &mut self,
        uid: &str,
        scene: &str,
        token: &str,
        id: u64,
        tx: Sender,
    ) -> bool {
        if self.scene_id() != Some(scene) || !self.valid_scene_member(uid) {
            return false;
        }
        let Some(member) = self.members.get_mut(uid) else {
            return false;
        };
        if member.scene_token != token {
            return false;
        }
        member.battle = Some((id, tx));
        member.battle_lost_at = None;
        let new_token = member.scene_token.clone();
        let game = self.game.as_mut().expect("known scene");
        game.seats.get_mut(uid).expect("known member").entered = true;
        let players = game
            .seats
            .iter()
            .filter_map(|(uid, seat)| {
                self.members
                    .get(uid)
                    .map(|member| member.player(uid, seat.standing.shield == 2))
            })
            .collect();
        let channel = &self.members[uid].battle;
        send(
            channel,
            ServerMessage::Join(Join {
                code: 0,
                now_ts: wire_now(),
                scene_create_ts: game.created,
                new_token,
                stage_id: self.mode.stage_id.clone(),
                stage_seed: game.stage_seed,
                players,
                npc_ids: game.npcs(),
            }),
        );
        if game.phase != Phase::Loading {
            send(
                channel,
                ServerMessage::ClientState(game.client_state(uid, self.mode.select_final_seconds)),
            );
        }
        self.broadcast_team();
        true
    }

    pub fn disconnect(&mut self, uid: &str, id: u64, battle: bool) {
        let Some(member) = self.members.get_mut(uid) else {
            return;
        };
        let connection = if battle {
            &mut member.battle
        } else {
            &mut member.team
        };
        if connection
            .as_ref()
            .is_some_and(|(current, _)| *current == id)
        {
            *connection = None;
            if battle {
                member.battle_lost_at = Some(Instant::now());
            } else {
                member.team_lost_at = Some(Instant::now());
            }
            self.broadcast_team();
        }
    }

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

    fn quit_battle(&mut self, uid: &str) {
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

    fn start(&mut self, now: Instant) {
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

    fn broadcast_battle(&self, message: ServerMessage) {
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

    fn broadcast_state(&self) {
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

    fn save_receipt(&mut self, uid: &str, early_quit: bool) {
        let Some(game) = &self.game else { return };
        let Some(seat) = game.seats.get(uid).filter(|seat| !seat.npc && seat.entered) else {
            return;
        };
        let rank_list = game.rank_list(&self.mode, &self.members, uid);
        // 无多数的轮次仍保留在回放中，贡献积分只按已结算轮次的原表下标计算。
        let round_indices: Vec<_> = game
            .sides
            .iter()
            .enumerate()
            .filter_map(|(index, &side)| (side != 0).then_some(index))
            .take(usize::from(seat.standing.rounds))
            .collect();
        let data = json!({
            "activityId":self.mode.activity_id,"sceneId":game.id,"modeId":self.mode.mode_id,
            "rankList":rank_list,"choiceCnt":seat.standing.choices,"choices":seat.choices,
            "bestStreak":seat.standing.best_streak,"correct":seat.standing.correct,
            "round":seat.standing.rounds,"roundIndices":round_indices,"earlyQuit":early_quit,
            "forcedAllInWin":seat.forced_all_in_win,"allInEliminated":seat.all_in_eliminated
        });
        let now = Instant::now();
        self.receipts
            .entry((game.id.clone(), uid.to_owned()))
            .or_insert(Receipt {
                data,
                retry: Some(now),
                expires: now + Duration::from_secs(600),
            });
    }

    pub fn outcome(&self, scene: &str, uid: &str) -> Option<Value> {
        self.receipts
            .get(&(scene.to_owned(), uid.to_owned()))
            .map(|receipt| receipt.data.clone())
    }

    pub fn pending_outcomes(&mut self) -> impl Iterator<Item = Outcome> + '_ {
        let now = Instant::now();
        let room_id = &self.id;
        self.receipts
            .iter_mut()
            .filter_map(move |((scene, uid), receipt)| {
                if !receipt.retry.is_some_and(|retry| retry <= now) {
                    return None;
                }
                receipt.retry = None;
                Some(Outcome {
                    room_id: room_id.clone(),
                    scene_id: scene.clone(),
                    uid: uid.clone(),
                    data: receipt.data.clone(),
                })
            })
    }

    pub fn complete_outcome(&mut self, scene: &str, uid: &str, saved: bool) {
        let key = (scene.to_owned(), uid.to_owned());
        if saved {
            self.receipts.remove(&key);
        } else if let Some(receipt) = self.receipts.get_mut(&key) {
            receipt.retry = Some(Instant::now() + Duration::from_secs(5));
        }
    }
}

impl Game {
    fn npcs(&self) -> Vec<String> {
        self.seats
            .iter()
            .filter(|(_, seat)| seat.npc)
            .map(|(uid, _)| uid.clone())
            .collect()
    }

    fn enter(&mut self, mode: &Mode, now: Instant) {
        self.phase = Phase::Entry;
        self.index = 0;
        self.round_seed = (OsRng.next_u32()).max(1);
        self.seeds.push(self.round_seed);
        self.deadline = now + seconds(mode.entry_seconds);
        for seat in self.seats.values_mut() {
            seat.standing.enter_round(mode, self.round);
            seat.result = None;
            seat.wager = Wager::default();
            seat.wager_at = None;
            seat.npc_wagers.clear();
            seat.wager_ts = 0;
        }
    }

    fn report_npc_wager(&mut self, mode: &Mode, reporter: &str, npc: &str, wager: Wager) -> bool {
        if !self
            .seats
            .get(reporter)
            .is_some_and(|seat| seat.entered && !seat.quit)
        {
            return false;
        }
        let observers = self
            .seats
            .values()
            .filter(|seat| !seat.npc && seat.entered && !seat.quit)
            .count();
        let Some(npc) = self.seats.get_mut(npc).filter(|seat| seat.npc) else {
            return false;
        };
        let Some(wager) = npc.standing.validate_bet(mode, self.round, wager) else {
            return false;
        };
        if npc.npc_wagers.contains_key(reporter) {
            return false;
        }
        npc.npc_wagers.insert(reporter.to_owned(), wager);
        let consensus = npc
            .npc_wagers
            .values()
            .filter(|candidate| **candidate == wager)
            .count();
        if consensus * 2 > observers {
            npc.wager = wager;
            npc.wager_at = Some(Instant::now());
            npc.wager_ts = wire_now();
            return true;
        }
        false
    }

    fn prepare_wagers(&mut self, mode: &Mode) {
        for (index, seat) in self.seats.values_mut().enumerate() {
            if seat.quit || seat.standing.funds == 0 {
                continue;
            }
            if seat.wager_at.is_none() && (seat.npc || mode.kind == ModeKind::Stand) {
                let value = self
                    .round_seed
                    .wrapping_mul(1_664_525)
                    .wrapping_add((index as u32 + 1).wrapping_mul(1_013_904_223))
                    .rotate_left(11);
                let choice = Wager {
                    side: 1 + (value & 1) as u8,
                    all_in: false,
                };
                seat.wager = seat
                    .standing
                    .validate_bet(mode, self.round, choice)
                    .unwrap_or_default();
            }
        }
    }

    fn reported_result(&self, timeout: bool) -> Option<u8> {
        let mut votes = [0usize; 4];
        let mut eligible = 0;
        for seat in self
            .seats
            .values()
            .filter(|seat| !seat.npc && !seat.quit && seat.entered)
        {
            eligible += 1;
            if let Some(side) = seat.result {
                votes[side as usize] += 1;
            }
        }
        (1..=3)
            .find(|&side| votes[side] * 2 > eligible)
            .map(|side| side as u8)
            .or_else(|| (timeout || eligible == 0).then_some(0))
    }

    fn settle(&mut self, mode: &Mode, result: u8) {
        self.sides.push(result);
        for seat in self.seats.values_mut().filter(|seat| !seat.quit) {
            if seat.standing.funds == 0 || result == 0 {
                seat.standing.settle(mode, self.round, result, seat.wager);
                continue;
            }
            let cost = mode
                .bet_scores
                .get(self.round as usize)
                .copied()
                .unwrap_or(0);
            let forced = seat.wager.all_in && i64::from(seat.standing.funds) < cost;
            let correct_before = seat.standing.correct;
            let choice = if seat.wager.all_in {
                2
            } else if matches!(seat.wager.side, 1 | 2) {
                1
            } else {
                0
            };
            seat.choices.push(choice);
            seat.standing.settle(mode, self.round, result, seat.wager);
            seat.forced_all_in_win |= forced && seat.standing.correct > correct_before;
            seat.all_in_eliminated |= seat.wager.all_in && seat.standing.funds == 0;
        }
    }

    fn step(&self, index: u32) -> Step {
        Step {
            index,
            duration: 100,
            check_seq: -1,
            round: self.round,
        }
    }

    fn next_step(&mut self) -> Step {
        let step = self.step(self.index);
        self.index += 1;
        step
    }

    fn steps_from(&self, seq: i32) -> Vec<Step> {
        let start = seq.max(0) as u32;
        if self.index.saturating_sub(start) > 128 {
            // 客户端会以内插补齐两个历史步之间的空洞。当前步长固定，且没有同步操作。
            return vec![self.step(start), self.step(self.index - 1)];
        }
        (start..self.index).map(|index| self.step(index)).collect()
    }

    fn client_state(&self, viewer: &str, final_seconds: i64) -> ClientState {
        let entry = (self.phase != Phase::Loading).then(|| Entry {
            seed: self.round_seed,
            seed_history: self
                .seeds
                .iter()
                .take(self.round as usize)
                .copied()
                .collect(),
            side_history: self
                .sides
                .iter()
                .take(self.round as usize)
                .copied()
                .collect(),
        });
        let bets = if matches!(self.phase, Phase::Bet | Phase::Battle) {
            let visible = self.phase == Phase::Battle
                || self.deadline.saturating_duration_since(Instant::now()) > seconds(final_seconds);
            self.seats
                .iter()
                .filter(|(uid, seat)| {
                    !seat.quit && seat.wager.side != 0 && (visible || *uid == viewer)
                })
                .map(|(uid, seat)| Bet {
                    uid: uid.clone(),
                    side: seat.wager.side,
                    all_in: seat.wager.all_in,
                    streak: seat.standing.streak,
                    update_ts: seat.wager_ts,
                })
                .collect()
        } else {
            Vec::new()
        };
        let leaderboard = if matches!(self.phase, Phase::Settle | Phase::Finish) {
            self.seats
                .iter()
                .map(|(uid, seat)| {
                    let standing = &seat.standing;
                    Leader {
                        uid: uid.clone(),
                        old_money: standing.last.old,
                        new_money: standing.last.new,
                        max_round: standing.survived,
                        streak: standing.streak,
                        result: standing.last.result,
                        bet: standing.last.bet,
                        shield_state: standing.shield,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        ClientState {
            state: self.phase as u8,
            round: self.round,
            end_ts: wire_deadline(self.deadline),
            entry,
            bets,
            leaderboard,
        }
    }

    fn rank_list(
        &self,
        mode: &Mode,
        members: &BTreeMap<String, Member>,
        viewer: &str,
    ) -> Vec<Value> {
        let mut scores: Vec<_> = self
            .seats
            .iter()
            .filter(|(_, seat)| seat.entered)
            .map(|(uid, seat)| (uid, seat.standing.score(mode.kind), seat.npc))
            .collect();
        scores.sort_by(|(a, sa, _), (b, sb, _)| sb.cmp(sa).then_with(|| a.cmp(b)));
        let mut previous = None;
        let mut rank = 0;
        scores
            .into_iter()
            .enumerate()
            .map(|(index, (uid, score, npc))| {
                if previous != Some(score) {
                    rank = index + 1;
                    previous = Some(score);
                }
                let mut item =
                    json!({"id":uid,"rank":rank,"score":score,"isPlayer":u8::from(uid == viewer)});
                if !npc {
                    item["playerBrief"] = members
                        .get(uid)
                        .map(|member| member.profile.clone())
                        .unwrap_or(Value::Null);
                }
                item
            })
            .collect()
    }
}

fn send(connection: &Option<(u64, Sender)>, message: ServerMessage) {
    if let Some((_, tx)) = connection {
        let _ = tx.try_send(message);
    }
}

fn str_field(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

fn seconds(value: i64) -> Duration {
    Duration::from_secs(value.clamp(1, 3600) as u64)
}

fn wire_deadline(deadline: Instant) -> u64 {
    let remaining = deadline.saturating_duration_since(Instant::now());
    wire_now() + remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0)
}
