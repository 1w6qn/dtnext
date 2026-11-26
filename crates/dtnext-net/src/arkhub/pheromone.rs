use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use rand::{rngs::OsRng, RngCore};
use serde_json::Value;

use super::messages::SYNC_SCENE_NOTIFY;
use super::scene::{vector, Room};
use super::wire::ProtoBuilder;
use super::{packet, Context, Packet, Session};

pub(super) const LIFETIME: Duration = Duration::from_secs(120);
const SPAWN_PREFIX: u64 = 1 << 50;

pub(super) struct Spawn {
    room: Room,
    position: [f32; 3],
    deadline: Instant,
    data: Value,
}

impl Spawn {
    fn visible(&self, session: &Session, now: Instant) -> bool {
        self.deadline > now
            && self.room == session.scene.room
            && self.data["mapId"] == session.map_id
    }

    fn appearance(&self, id: u64) -> ProtoBuilder {
        let mut expiration = ProtoBuilder::new();
        expiration.varint(1, 2).varint(
            2,
            self.data["expiresAt"]
                .as_u64()
                .unwrap_or_default()
                .saturating_mul(1000),
        );
        let mut body = ProtoBuilder::new();
        body.varint(1, id)
            .varint(2, 101)
            .varint(3, self.data["templateId"].as_u64().unwrap_or_default())
            .bytes(6, vector(self.position).as_slice())
            .bytes(8, expiration.as_slice());
        body
    }
}

pub(super) fn new_id() -> u64 {
    SPAWN_PREFIX | (OsRng.next_u64() & (SPAWN_PREFIX - 1))
}

pub(super) fn publish(context: &Context, session: &Session, data: &Value) {
    let Some(id) = data["id"].as_u64() else {
        return;
    };
    let now = Instant::now();
    let mut spawns = context
        .state
        .arkhub()
        .pheromones
        .lock()
        .expect("ArkHub pheromones");
    spawns.retain(|_, spawn| spawn.deadline > now);
    spawns.insert(
        id,
        Spawn {
            room: session.scene.room.clone(),
            position: session.scene.position,
            deadline: now + LIFETIME,
            data: data.clone(),
        },
    );
}

pub(super) fn target(context: &Context, session: &Session, id: u64) -> Option<Value> {
    let spawns = context.state.arkhub().pheromones.lock().ok()?;
    spawns
        .get(&id)
        .filter(|spawn| spawn.visible(session, Instant::now()))
        .map(|spawn| spawn.data.clone())
}

pub(super) fn sync(
    context: &Context,
    session: &Session,
    known: &mut BTreeSet<u64>,
) -> Option<Packet> {
    let mut spawns = context.state.arkhub().pheromones.lock().ok()?;
    let now = Instant::now();
    spawns.retain(|_, spawn| spawn.deadline > now);
    let mut body = ProtoBuilder::new();
    let mut visible = BTreeSet::new();
    for (&id, spawn) in spawns
        .iter()
        .filter(|(_, spawn)| spawn.visible(session, now))
    {
        visible.insert(id);
        if !known.contains(&id) {
            body.bytes(1, spawn.appearance(id).as_slice());
        }
    }
    body.packed_varints(2, known.difference(&visible).copied());
    *known = visible;
    (!body.as_slice().is_empty()).then(|| packet(SYNC_SCENE_NOTIFY, body))
}
