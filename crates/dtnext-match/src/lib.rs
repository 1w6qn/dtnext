//! 每位玩家的结算至少投递一次，各分片用自己的收据去重，跨玩家没有原子提交。

pub mod battle;
pub mod lobby;
mod outbox;
pub mod time_codec;

pub use battle::{Battle, BattleStart, Member, Settlement, SCENE_TIME};
pub use outbox::{Delivery, Preparation, Work};

use std::path::Path;

use rand::{rngs::OsRng, RngCore};

pub fn random_token() -> String {
    let mut bytes = [0_u8; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
}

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
