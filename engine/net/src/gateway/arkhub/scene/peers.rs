use super::documents::{player_documents, Layout};
use super::*;
const ATTR_PIXEL_SHOW_ID: u64 = 8;
const ATTR_CREATURE_FOLLOW: u64 = 1;

pub(super) async fn interact(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(bytes)?;
    if session.entered && session.map_id == HALL_MAP_ID && request.num(2) == Some(1) {
        return play::table_duel(
            session,
            context,
            request.num(1).unwrap_or_default(),
            request.num(3).unwrap_or_default() as i32,
            sequence,
        )
        .await;
    }
    let target = request
        .num(1)
        .and_then(|id| context.state.arkhub.peer(session, id));
    let result = if session.entered && target.is_some() {
        0
    } else {
        SCENE_NOT_FOUND
    };
    Ok(vec![sequenced(
        INTERACT_WITH_UNIT_RESP,
        sequence,
        code_body(result),
    )])
}

pub(super) fn role_play(
    session: &Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let mut role = ProtoBuilder::new();
    role.varint(1, request.num(3).unwrap_or_default())
        .string(2, request.string(1).unwrap_or_default())
        .string(3, request.string(2).unwrap_or_default());
    let mut step = code_body(unit_id(&session.uid));
    step.bytes(7, role.as_slice());
    let mut sync = ProtoBuilder::new();
    sync.bytes(1, step.as_slice());
    for peer in context.state.arkhub.peers(session) {
        context
            .state
            .arkhub
            .notify(&peer.uid, packet(SYNC_STATE_NOTIFY, sync.clone()));
    }
    Ok(Vec::new())
}

pub(in super::super) async fn reconnect(session: &Session, context: &Context) -> Packet {
    let Some(profile) = command(context, &session.uid, "profile", json!({})).await else {
        return error_packet(SERVER_INTERNAL);
    };
    let mut data = code_body(session.state_mask);
    let now = context.clock.server_time_seconds();
    player_documents(
        &mut data,
        Layout::Reconnect,
        &profile,
        &session.scene.guide_flags,
        &pixel::Display::profile(&profile, now),
        now,
    );
    let mut body = ProtoBuilder::new();
    body.bytes(1, data.as_slice());
    for peer in context.state.arkhub.peers(session).iter().take(64) {
        body.bytes(2, appearance(peer).as_slice());
    }
    if let Some(battle_id) = session.play.battle_id() {
        body.varint(3, battle_id);
    }
    if body.as_slice().len() > MAX_FRAME_LEN - HEADER_LEN {
        return error_packet(SERVER_INTERNAL);
    }
    packet(ON_RECONNECT_NOTIFY, body)
}

fn appearance(peer: &Session) -> ProtoBuilder {
    let mut body = code_body(unit_id(&peer.uid));
    body.varint(2, 0)
        .varint(4, peer.state_mask)
        .bytes(6, vector(peer.scene.position).as_slice())
        .bytes(7, &peer.scene.brief)
        .bytes(
            8,
            int_pair(ATTR_CREATURE_FOLLOW, peer.scene.following_template).as_slice(),
        )
        .bytes(
            8,
            int_pair(ATTR_PIXEL_SHOW_ID, peer.scene.pixel.visible_id).as_slice(),
        );
    body
}

#[derive(PartialEq)]
pub(in super::super) struct PeerState {
    brief: Vec<u8>,
    position: [f32; 3],
    mask: u64,
    shrink: u64,
    move_time: u64,
    pixel_id: u64,
    following_template: u64,
}

pub(in super::super) fn sync_peers(
    session: &Session,
    context: &Context,
    known: &mut BTreeMap<u64, PeerState>,
) -> Vec<Packet> {
    let mut peers = context.state.arkhub.peers(session);
    peers.sort_unstable_by(|a, b| a.uid.cmp(&b.uid));
    let mut next = BTreeMap::new();
    let mut scene = ProtoBuilder::new();
    let mut movement = ProtoBuilder::new();
    for peer in peers.into_iter().take(64) {
        let id = unit_id(&peer.uid);
        let previous = known.get(&id);
        if previous.is_none_or(|entry| entry.brief != peer.scene.brief) {
            scene.bytes(1, appearance(&peer).as_slice());
        }
        let current = PeerState {
            brief: peer.scene.brief,
            position: peer.scene.position,
            mask: peer.state_mask,
            shrink: peer.scene.shrink,
            move_time: peer.scene.move_time,
            pixel_id: peer.scene.pixel.visible_id,
            following_template: peer.scene.following_template,
        };
        if let Some(previous) = previous.filter(|entry| **entry != current) {
            movement.bytes(1, current.step(id, previous).as_slice());
        }
        next.insert(id, current);
    }
    scene.packed_varints(2, known.keys().filter(|id| !next.contains_key(id)).copied());
    *known = next;
    let mut output = Vec::new();
    if !scene.as_slice().is_empty() {
        output.push(packet(SYNC_SCENE_NOTIFY, scene));
    }
    if !movement.as_slice().is_empty() {
        output.push(packet(SYNC_STATE_NOTIFY, movement));
    }
    output
}

impl PeerState {
    fn step(&self, id: u64, previous: &Self) -> ProtoBuilder {
        let mut step = code_body(id);
        step.varint(2, self.mask)
            .varint(3, self.shrink)
            .bytes(4, vector(self.position).as_slice())
            .varint(5, self.move_time);
        if previous.pixel_id != self.pixel_id {
            step.bytes(6, int_pair(ATTR_PIXEL_SHOW_ID, self.pixel_id).as_slice());
        }
        if previous.following_template != self.following_template {
            step.bytes(
                6,
                int_pair(ATTR_CREATURE_FOLLOW, self.following_template).as_slice(),
            );
        }
        step
    }
}
