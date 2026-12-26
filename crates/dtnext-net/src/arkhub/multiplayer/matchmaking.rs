use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{Duels, Game, MATCHING};
use crate::arkhub::duel_round::{DuelConfig, LOADING, SETTLE};
use crate::arkhub::play::player_alter;
use crate::arkhub::scene::HALL_MAP_ID;
use crate::arkhub::{Context, Packet, Session};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Queue {
    mode: u64,
    table: Option<(u32, u64)>,
}

pub(super) struct Waiting {
    queue: Queue,
    pub(super) uid: String,
    token: String,
    pub(super) player: Value,
    until: Instant,
}

pub(in crate::arkhub) fn join(
    session: &mut Session,
    context: &Context,
    config: DuelConfig,
    info: Value,
    target: u64,
) -> Option<Packet> {
    let mode = config.mode;
    let count = info["playersRequired"].as_u64()? as usize;
    if session.map_id != HALL_MAP_ID || !matches!(count, 2 | 4) {
        return None;
    }
    let gateway = &context.state.arkhub;
    let mut duels = gateway.duels.lock().expect("ArkHub duels");
    duels.clean();
    if duels
        .games
        .values()
        .any(|game| game.stage.kind != SETTLE && game.players.contains_key(&session.uid))
    {
        return None;
    }
    let queue = Queue {
        mode,
        table: (info["matching"] != true).then_some((session.scene.room.id, target)),
    };
    duels.waiting.retain(|entry| entry.uid != session.uid);
    let available = duels
        .waiting
        .iter()
        .filter(|entry| {
            entry.queue == queue
                && gateway
                    .connected_hall_session(&entry.uid)
                    .is_some_and(|peer| {
                        // 入队先于连接发布状态，匹配状态以队列为准。
                        peer.token == entry.token
                            && queue.table.is_none_or(|(id, _)| peer.scene.room.id == id)
                    })
        })
        .take(count - 1)
        .map(|entry| entry.uid.clone())
        .collect::<BTreeSet<_>>();
    let entry = Waiting {
        queue,
        uid: session.uid.clone(),
        token: session.token.clone(),
        player: info["players"][0].clone(),
        until: Instant::now() + Duration::from_secs(90),
    };
    if available.len() == count - 1 {
        let mut entries = duels
            .waiting
            .extract_if(.., |waiting| available.contains(&waiting.uid))
            .collect::<Vec<_>>();
        entries.push(entry);
        let game = Game::new(context, config, info, entries);
        duels.games.insert(game.battle_id, game);
    } else {
        duels.waiting.push(entry);
    }
    session.play.multiplayer_mode = Some(mode);
    session.state_mask |= MATCHING;
    Some(player_alter(Some(session.state_mask), None, None))
}

impl Duels {
    pub(super) fn clean(&mut self) {
        let now = Instant::now();
        self.waiting.retain(|entry| entry.until > now);
        self.games.retain(|_, game| {
            if game.stage.kind == SETTLE {
                game.stage.deadline > now && game.players.values().any(|player| !player.finished)
            } else {
                game.stage.deadline + Duration::from_secs(300) > now
            }
        });
    }

    pub(super) fn refresh_waiting(&mut self, session: &Session, mode: u64) -> bool {
        let Some(entry) = self
            .waiting
            .iter_mut()
            .find(|entry| entry.uid == session.uid && entry.queue.mode == mode)
        else {
            return false;
        };
        entry.token.clone_from(&session.token);
        true
    }

    pub(super) fn cancel_match(&mut self, context: &Context, uid: &str) {
        self.waiting.retain(|entry| entry.uid != uid);
        if let Some(game) = self
            .games
            .values_mut()
            .find(|game| game.stage.kind == LOADING && game.players.contains_key(uid))
        {
            game.terminate(context);
        }
    }
}
