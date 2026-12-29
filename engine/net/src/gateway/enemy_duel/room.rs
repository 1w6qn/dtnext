mod commands;
mod connection;
mod game;
mod progress;
mod receipts;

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
