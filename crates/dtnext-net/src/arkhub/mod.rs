mod duel_round;
mod exchange;
mod http;
pub(crate) use http::{process_invite, refresh_invites, send_invite};
mod messages;
mod multiplayer;
mod pheromone;
mod pixel;
mod play;
mod scene;
mod wire;

pub(crate) use http::{
    dispatch as http_dispatch, download as http_download, Request as HttpRequest, BODY_LIMIT,
};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dtnext_clock::Clock;
use dtnext_shard::{ArkhubCommand, ShardRequest, ShardResult};
use rand::{rngs::OsRng, RngCore};
use serde_json::Value;
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;

use crate::{user_accounts::GameSession, AuthMode, ServerState};
use messages::*;
use wire::{Frame, ProtoBuilder, ProtoReader, ProtoValue};

const RECONNECT_TTL: Duration = Duration::from_secs(300);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 512;

#[derive(Default)]
pub(crate) struct Gateway {
    port: u16,
    host: Option<String>,
    reconnect: Mutex<HashMap<String, Reconnect>>,
    exchanges: Mutex<BTreeMap<(String, String), exchange::Offer>>,
    duels: Mutex<multiplayer::Duels>,
    pheromones: Mutex<BTreeMap<u64, pheromone::Spawn>>,
}

struct Reconnect {
    expires: Instant,
    session: Session,
    sender: Option<mpsc::Sender<Packet>>,
    private_room_created: Option<Instant>,
}

impl Gateway {
    pub(crate) fn new(port: u16, host: Option<String>) -> Self {
        Self {
            port,
            host,
            ..Self::default()
        }
    }

    pub(crate) fn battle_expire(&self, uid: &str, now: i64) -> Option<i64> {
        self.duels.lock().ok()?.battle_expire(uid, now)
    }

    fn address<'a>(&'a self, request_host: &'a str) -> Option<(&'a str, u16)> {
        let host = self
            .host
            .as_deref()
            .filter(|host| !host.is_empty())
            .unwrap_or(request_host);
        (self.port != 0 && !host.is_empty()).then_some((host, self.port))
    }

    fn authenticate(
        &self,
        state: &ServerState,
        uid: &str,
        token: &str,
        login: bool,
    ) -> Option<Session> {
        let initial = if login {
            let source_session = if state.auth_mode() == AuthMode::Managed {
                Some(state.accounts.as_ref()?.game_session(uid, token)?)
            } else {
                state.authenticate(Some(uid), Some(token))?;
                None
            };
            Some(Session {
                uid: uid.to_owned(),
                source_session,
                ..Session::default()
            })
        } else {
            None
        };
        let now = Instant::now();
        let mut reconnect = self.reconnect.lock().ok()?;
        reconnect.retain(|_, entry| entry.expires > now);
        let mut session = if let Some(session) = initial {
            session
        } else {
            let entry = reconnect.get(uid)?;
            if entry.session.token != token {
                return None;
            }
            entry.session.clone()
        };
        if !session.source_session_active() {
            return None;
        }
        if !reconnect.contains_key(uid) && reconnect.len() >= MAX_CONNECTIONS * 2 {
            let expired_first = reconnect
                .iter()
                .min_by_key(|(_, entry)| entry.expires)?
                .0
                .clone();
            reconnect.remove(&expired_first);
        }
        let mut rng = OsRng;
        session.token = format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64());
        let private_room_created = reconnect
            .get(uid)
            .and_then(|entry| entry.private_room_created);
        reconnect.insert(
            uid.to_string(),
            Reconnect {
                session: session.clone(),
                expires: now + RECONNECT_TTL,
                sender: None,
                private_room_created,
            },
        );
        Some(session)
    }

    fn current(&self, session: &Session) -> bool {
        if !session.source_session_active() {
            return false;
        }
        let Ok(mut reconnect) = self.reconnect.lock() else {
            return false;
        };
        let Some(entry) = reconnect.get_mut(&session.uid) else {
            return false;
        };
        if entry.session.token != session.token {
            return false;
        }
        entry.expires = Instant::now() + RECONNECT_TTL;
        true
    }

    fn publish(&self, session: &Session, sender: &mpsc::Sender<Packet>) -> bool {
        let Ok(mut reconnect) = self.reconnect.lock() else {
            return false;
        };
        let Some(entry) = reconnect.get_mut(&session.uid) else {
            return false;
        };
        if entry.session.token != session.token {
            return false;
        }
        entry.session.clone_from(session);
        entry.sender = Some(sender.clone());
        entry.expires = Instant::now() + RECONNECT_TTL;
        true
    }

    fn peers(&self, session: &Session) -> Vec<Session> {
        let Ok(reconnect) = self.reconnect.lock() else {
            return Vec::new();
        };
        reconnect
            .values()
            .filter(|entry| {
                entry.session.uid != session.uid
                    && entry.session.entered
                    && entry.session.map_id == session.map_id
                    && entry.session.scene.room == session.scene.room
                    && entry
                        .sender
                        .as_ref()
                        .is_some_and(|sender| !sender.is_closed())
            })
            .map(|entry| entry.session.clone())
            .collect()
    }

    fn private_room(&self, id: Option<u32>, code: &str) -> Option<scene::Room> {
        let reconnect = self.reconnect.lock().ok()?;
        reconnect.values().find_map(|entry| {
            let room = &entry.session.scene.room;
            (entry.session.entered
                && entry.session.map_id == scene::HALL_MAP_ID
                && id.is_none_or(|id| room.id == id)
                && !code.is_empty()
                && room.code.eq_ignore_ascii_case(code)
                && entry
                    .sender
                    .as_ref()
                    .is_some_and(|sender| !sender.is_closed()))
            .then(|| room.clone())
        })
    }

    fn public_room(&self, map: i32, exclude: Option<u32>) -> scene::Room {
        let mut count = BTreeMap::<u32, usize>::new();
        if let Ok(sessions) = self.reconnect.lock() {
            for entry in sessions.values().filter(|entry| {
                entry.session.entered
                    && entry.session.map_id == map
                    && entry.session.scene.room.owner.is_empty()
                    && entry
                        .sender
                        .as_ref()
                        .is_some_and(|sender| !sender.is_closed())
            }) {
                *count.entry(entry.session.scene.room.id).or_default() += 1;
            }
        }
        let line = (1..)
            .find(|id| Some(*id) != exclude && count.get(id).copied().unwrap_or_default() < 30)
            .unwrap_or(1);
        scene::Room::public(line)
    }

    fn reserve_private_room(&self, uid: &str) -> bool {
        let Ok(mut sessions) = self.reconnect.lock() else {
            return false;
        };
        let Some(entry) = sessions.get_mut(uid) else {
            return false;
        };
        let now = Instant::now();
        if entry
            .private_room_created
            .is_some_and(|at| now.duration_since(at) < RECONNECT_TTL)
        {
            return false;
        }
        entry.private_room_created = Some(now);
        true
    }

    fn connected_hall_session(&self, uid: &str) -> Option<Session> {
        let reconnect = self.reconnect.lock().ok()?;
        let entry = reconnect.get(uid)?;
        (entry.session.entered
            && entry.session.map_id == scene::HALL_MAP_ID
            && entry
                .sender
                .as_ref()
                .is_some_and(|sender| !sender.is_closed()))
        .then(|| entry.session.clone())
    }

    fn hall_room(&self, uid: &str) -> Option<scene::Room> {
        self.connected_hall_session(uid)
            .map(|session| session.scene.room)
    }

    fn notify(&self, uid: &str, packet: Packet) {
        if let Ok(sessions) = self.reconnect.lock() {
            if let Some(sender) = sessions.get(uid).and_then(|entry| entry.sender.as_ref()) {
                let _ = sender.try_send(packet);
            }
        }
    }

    fn peer(&self, session: &Session, unit_id: u64) -> Option<Session> {
        self.peers(session)
            .into_iter()
            .find(|peer| scene::unit_id(&peer.uid) == unit_id)
    }
}

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    tracing::info!(address = %listener.local_addr()?, "ArkHub TCP listener ready");
    let context = Arc::new(Context { state, clock });
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = accepted?;
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else { continue };
                let context = Arc::clone(&context);
                connections.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection(stream, &context).await {
                        tracing::debug!(%peer, %error, "ArkHub connection closed");
                    }
                });
            }
            _ = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

struct Context {
    state: Arc<ServerState>,
    clock: Clock,
}

#[derive(Clone)]
struct Session {
    uid: String,
    token: String,
    source_session: Option<Arc<GameSession>>,
    map_id: i32,
    state_mask: u64,
    entered: bool,
    play: play::PlayState,
    scene: scene::SceneState,
}

impl Session {
    fn source_session_active(&self) -> bool {
        self.source_session.as_ref().is_none_or(|source| source.active())
    }
}

impl Default for Session {
    fn default() -> Self {
        Self {
            uid: String::new(),
            token: String::new(),
            source_session: None,
            map_id: scene::HALL_MAP_ID,
            state_mask: 0,
            entered: false,
            play: play::PlayState::default(),
            scene: scene::SceneState::default(),
        }
    }
}

struct Packet {
    main_id: u32,
    sub_id: u64,
    body: Vec<u8>,
}

async fn read_frames(mut stream: OwnedReadHalf, incoming: mpsc::Sender<io::Result<Frame>>) {
    loop {
        let result = match tokio::time::timeout(IO_TIMEOUT, wire::read_frame(&mut stream)).await {
            Ok(Ok(Some(frame))) => Ok(frame),
            Ok(Ok(None)) => break,
            Ok(Err(error)) => Err(error),
            Err(error) => Err(io::Error::from(error)),
        };
        let failed = result.is_err();
        if incoming.send(result).await.is_err() || failed {
            break;
        }
    }
}

async fn connection(stream: TcpStream, context: &Context) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (read, mut write) = stream.into_split();
    let (incoming, mut frames) = mpsc::channel(4);
    let mut reader = JoinSet::new();
    reader.spawn(read_frames(read, incoming));
    let (sender, mut notifications) = mpsc::channel(32);
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut session = Session::default();
    let mut known = BTreeMap::new();
    let mut known_spawns = BTreeSet::new();
    loop {
        let output = tokio::select! {
            received = frames.recv() => {
                let Some(frame) = received else { return Ok(()) };
                let frame = frame?;
                let room = session.scene.room.clone();
                let map = session.map_id;
                let previous = session.scene.position;
                let mut output = handle_frame(&mut session, context, &frame).await?;
                if frame.main_id == GAMEPLAY_MAIN_ID && frame.sub_id == MOVE_REQ && output.is_empty() {
                    output.extend(play::walk_for_encounter(&mut session, context, previous).await);
                }
                if !session.uid.is_empty() && !context.state.arkhub().publish(&session, &sender) {
                    return Ok(());
                }
                if room != session.scene.room || map != session.map_id || !session.entered {
                    known.clear();
                    known_spawns.clear();
                }
                output
            }
            Some(mut packet) = notifications.recv(), if !session.uid.is_empty() => {
                if !context.state.arkhub().current(&session) {
                    return Ok(());
                }
                if packet.sub_id == CREATURE_ALTER_NOTIFY && fields(&packet.body)?.num(5) == Some(0) {
                    if let Some(dex) = command(context, &session.uid, "profileDex", Value::Null).await {
                        session.scene.following_template = play::number(&dex, "followingCreatureTemplateId");
                        if let Some(current) = dex["followingCreatureUniqueId"].as_u64().filter(|&id| id > 0) {
                            let mut field = ProtoBuilder::new();
                            field.varint(5, current);
                            packet.body.extend_from_slice(field.as_slice());
                        }
                    }
                    if !context.state.arkhub().publish(&session, &sender) {
                        return Ok(());
                    }
                }
                vec![packet]
            }
            _ = tick.tick(), if session.entered => {
                if !context.state.arkhub().current(&session) {
                    return Ok(());
                }
                let mut output = scene::sync_peers(&session, context, &mut known);
                output.extend(pheromone::sync(context, &session, &mut known_spawns));
                output.extend(play::poll_duel(&mut session, context).await);
                if !context.state.arkhub().publish(&session, &sender) {
                    return Ok(());
                }
                output
            },
        };
        for Packet {
            main_id,
            sub_id,
            body,
        } in output
        {
            tokio::time::timeout(
                IO_TIMEOUT,
                wire::write_frame(&mut write, main_id, sub_id, &body),
            )
            .await??;
        }
    }
}

async fn handle_frame(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    if !session.uid.is_empty() && !context.state.arkhub().current(session) {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "ArkHub session superseded",
        ));
    }
    match frame.main_id {
        LOGIN_MAIN_ID if session.uid.is_empty() => login(context, session, frame).await,
        PING if frame.sub_id == 0 && frame.body.len() == 8 => {
            let mut body = frame.body.clone();
            let now = context.clock.server_time_seconds().max(0) as u64;
            body.extend_from_slice(&now.saturating_mul(1000).to_be_bytes());
            Ok(vec![Packet {
                main_id: PONG,
                sub_id: 0,
                body,
            }])
        }
        GAMEPLAY_MAIN_ID if !session.uid.is_empty() => gameplay(context, session, frame).await,
        _ => Ok(Vec::new()),
    }
}

async fn login(context: &Context, session: &mut Session, frame: &Frame) -> io::Result<Vec<Packet>> {
    let is_login = match frame.sub_id {
        LOGIN_REQ => true,
        RECONNECT_REQ => false,
        _ => return Err(invalid()),
    };
    let body = fields(&frame.body)?;
    let mut response = ProtoBuilder::new();
    let authenticated = body.string(1).zip(body.string(2))
        .filter(|(uid, _)| is_login || (!uid.is_empty() && uid.len() <= 64))
        .and_then(|(uid, token)| {
            context.state.arkhub().authenticate(&context.state, uid, token, is_login)
        });
    if let Some(restored) = authenticated {
        *session = restored;
        response.varint(1, 100);
        if is_login {
            response.varint(2, 2000).string(3, &session.token);
        } else {
            response.string(2, &session.token);
        }
    } else {
        response.varint(1, 101);
    }
    let sub_id = if is_login { LOGIN_RESP } else { RECONNECT_RESP };
    let mut output = vec![Packet {
        main_id: LOGIN_MAIN_ID,
        sub_id,
        body: response.into_bytes(),
    }];
    if !is_login && session.entered {
        output.push(scene::reconnect(session, context).await);
        output.extend(play::resume_duel(session, context).await);
    }
    Ok(output)
}

async fn gameplay(
    context: &Context,
    session: &mut Session,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    if let Some(output) = scene::dispatch(session, context, frame).await? {
        return Ok(output);
    }
    if session.entered {
        if let Some(output) = pixel::dispatch(session, context, frame).await? {
            return Ok(output);
        }
        if let Some(output) = play::dispatch(session, context, frame).await? {
            return Ok(output);
        }
    }
    tracing::debug!(
        sub_id = format_args!("{:#x}", frame.sub_id),
        "unhandled ArkHub frame"
    );
    Ok(Vec::new())
}

fn packet(sub_id: u64, body: ProtoBuilder) -> Packet {
    Packet {
        main_id: GAMEPLAY_MAIN_ID,
        sub_id,
        body: body.into_bytes(),
    }
}

fn error_packet(code: u64) -> Packet {
    let mut body = ProtoBuilder::new();
    body.varint(1, code);
    packet(NOTIFY_ERROR_MESSAGE_NOTIFY, body)
}

async fn command(context: &Context, uid: &str, action: &'static str, args: Value) -> Option<Value> {
    let reply = request(
        &context.state,
        uid,
        context.clock.server_time_seconds(),
        ArkhubCommand::Gateway { action, args },
    )
    .await?
    .ok()?;
    dtnext_json::from_slice(&reply.bytes).ok()
}

async fn request(
    state: &ServerState,
    uid: &str,
    now: i64,
    command: ArkhubCommand,
) -> Option<ShardResult> {
    let shard = state.handle_for(uid);
    send(shard, uid, now, command).await
}

async fn send(
    shard: &dtnext_shard::ShardHandle,
    uid: &str,
    now: i64,
    command: ArkhubCommand,
) -> Option<ShardResult> {
    let request = shard.request(|reply| ShardRequest::Arkhub {
        uid: uid.to_string(),
        now,
        command,
        reply,
    });
    tokio::time::timeout(IO_TIMEOUT, request).await.ok()?.ok()
}

struct Fields<'a>(Vec<wire::ProtoField<'a>>);

impl<'a> Fields<'a> {
    fn num(&self, number: u32) -> Option<u64> {
        self.0.iter().rev().find_map(|field| match field.value {
            ProtoValue::Varint(value) if field.number == number => Some(value),
            _ => None,
        })
    }

    fn bytes(&self, number: u32) -> Option<&'a [u8]> {
        self.messages(number).last()
    }

    fn string(&self, number: u32) -> Option<&'a str> {
        std::str::from_utf8(self.bytes(number)?).ok()
    }

    fn fixed32(&self, number: u32) -> Option<u32> {
        self.0.iter().rev().find_map(|field| match field.value {
            ProtoValue::Fixed32(value) if field.number == number => Some(value),
            _ => None,
        })
    }

    fn messages(&self, number: u32) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.0.iter().filter_map(move |field| match field.value {
            ProtoValue::Bytes(value) if field.number == number => Some(value),
            _ => None,
        })
    }

    fn numbers(&self, number: u32) -> io::Result<Vec<u64>> {
        let mut values = Vec::new();
        for field in self.0.iter().filter(|field| field.number == number) {
            match field.value {
                ProtoValue::Varint(value) => values.push(value),
                ProtoValue::Bytes(bytes) => {
                    let mut reader = ProtoReader::new(bytes);
                    while let Some(value) = reader.next_varint()? {
                        values.push(value);
                    }
                }
                _ => return Err(invalid()),
            }
        }
        Ok(values)
    }
}

fn fields(bytes: &[u8]) -> io::Result<Fields<'_>> {
    let mut reader = ProtoReader::new(bytes);
    let mut fields = Vec::new();
    while let Some(field) = reader.next_field()? {
        fields.push(field);
    }
    Ok(Fields(fields))
}

fn with_sequence(body: &[u8]) -> io::Result<(&[u8], Fields<'_>)> {
    let (sequence, payload) = body.split_at_checked(4).ok_or_else(invalid)?;
    Ok((sequence, fields(payload)?))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid ArkHub frame")
}
