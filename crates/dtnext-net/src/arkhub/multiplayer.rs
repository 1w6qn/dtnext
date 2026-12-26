mod dispatch;
mod game;
mod matchmaking;
mod poll;

use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::Value;

use super::duel_round::{DuelConfig, DuelStage, Lineup, RoundResult, SETTLE};
use super::play::player_alter;
use super::{Packet, Session};
pub(super) use dispatch::dispatch;
pub(super) use matchmaking::join;
use matchmaking::Waiting;
pub(super) use poll::poll;

const MATCHING: u64 = 0x200;
const DUEL_BATTLE: u64 = 0x800;
const OK: u64 = 100;

#[derive(Default)]
pub(super) struct Duels {
    waiting: Vec<Waiting>,
    games: BTreeMap<u64, Game>,
}

struct Game {
    info: Value,
    id: String,
    battle_id: u64,
    config: DuelConfig,
    stage: DuelStage,
    players: BTreeMap<String, Player>,
    rounds: Vec<RoundResult>,
    winner: Option<String>,
    terminated: bool,
}

struct Player {
    lineup: Lineup,
    started: bool,
    loaded: bool,
    prepared: bool,
    report: Option<Option<String>>,
    finished: bool,
}

impl Duels {
    pub(super) fn battle_expire(&self, uid: &str, now: i64) -> Option<i64> {
        let instant = Instant::now();
        self.games
            .values()
            .filter(|game| {
                game.stage.kind != SETTLE
                    && !game.terminated
                    && game.players.get(uid).is_some_and(|player| !player.finished)
            })
            .filter_map(|game| game.stage.deadline.checked_duration_since(instant))
            .filter(|remaining| !remaining.is_zero())
            .map(|remaining| now.saturating_add(remaining.as_secs().max(1) as i64))
            .max()
    }
}

fn clear(session: &mut Session) -> Packet {
    session.play.multiplayer_mode = None;
    session.play.multiplayer_id = None;
    session.play.multiplayer_revision = None;
    session.state_mask &= !(MATCHING | DUEL_BATTLE);
    player_alter(Some(session.state_mask), None, None)
}
