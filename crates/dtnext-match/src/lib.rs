//! Multiplayer application service, independent of HTTP/TCP and player shards.
//!
//! Rooms, matchmaking, rejoin authority and report agreement belong here. The
//! network layer only projects connections and lockstep frames. Completed
//! outcomes use a durable, at-least-once per-player outbox; player shards own
//! their authoritative idempotent receipts. This is not a cross-player commit.
//! The authority checkpoints live state together with per-player acknowledgments.

pub mod battle;
pub mod lobby;
mod outbox;
pub mod time_codec;

pub use battle::{Battle, BattleStart, Member, Settlement, SCENE_TIME};
pub use outbox::{Delivery, Preparation, Work};

use std::path::Path;

#[derive(Default)]
pub struct Service {
    pub lobby: lobby::Lobby,
    pub battles: battle::Battles,
}

impl Service {
    /// `None` deliberately selects an in-memory outbox (e.g. non-durable mode).
    /// Existing malformed journals fail closed and are never deleted/replaced.
    pub fn open(path: Option<&Path>) -> anyhow::Result<Self> {
        Ok(Self {
            lobby: lobby::Lobby::default(),
            battles: battle::Battles::open(path)?,
        })
    }
}
