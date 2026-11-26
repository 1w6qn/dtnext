mod codec;
mod room;

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dtnext_core::Clock;
use dtnext_rules::enemy_duel::Mode;
use dtnext_shard::ShardRequest;
use rand::{rngs::OsRng, Rng, RngCore};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Semaphore};
use tokio::time::{self, Instant};

use crate::state::ServerState;
use codec::{ClientMessage, ServerMessage};
use room::{Outcome, Room};

type Rooms = BTreeMap<String, Arc<Mutex<Room>>>;

#[derive(Default)]
pub struct Gateway {
    address: Option<(u16, Option<String>)>,
    rooms: Mutex<Rooms>,
}

impl Gateway {
    pub fn new(port: Option<u16>, host: Option<String>) -> Self {
        Self {
            address: port.map(|port| (port, host)),
            ..Self::default()
        }
    }

    pub(crate) fn address(&self, request_host: &str) -> Option<String> {
        let (port, host) = self.address.as_ref()?;
        let host = host.as_deref().unwrap_or(request_host);
        let ip = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = ip.parse::<IpAddr>() {
            return Some(SocketAddr::new(ip, *port).to_string());
        }
        if host.is_empty()
            || host.len() > 253
            || !host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        {
            return None;
        }
        Some(format!("{host}:{port}"))
    }

    pub(crate) fn create(&self, uid: &str, profile: Value, mode: Mode, address: String) -> Value {
        let mut rooms = lock(&self.rooms);
        if let Some(room) = find_member(&rooms, uid) {
            let room = lock(&room);
            if room.mode.is_room
                && room.mode.activity_id == mode.activity_id
                && room.mode.mode_id == mode.mode_id
                && room.owner == uid
            {
                return reply(json!({"result":0, "team":room.team_info(uid)}));
            }
            return reply(json!({"result":1, "team":null}));
        }
        if rooms.len() >= 1024 {
            return reply(json!({"result":3, "team":null}));
        }
        let room = insert_room(&mut rooms, uid, profile, mode, address);
        reply(json!({"result":0, "team":lock(&room).team_info(uid)}))
    }

    pub(crate) fn queue(&self, uid: &str, profile: Value, mode: Mode, address: String) -> Value {
        let mut rooms = lock(&self.rooms);
        if let Some(room) = find_member(&rooms, uid) {
            let room = lock(&room);
            let same = !room.mode.is_room
                && room.mode.activity_id == mode.activity_id
                && room.mode.mode_id == mode.mode_id;
            return reply(json!({"result":if same { 0 } else { 1 }}));
        }
        for room in rooms.values() {
            let mut room = lock(room);
            if !room.mode.is_room
                && room.mode.activity_id == mode.activity_id
                && room.mode.mode_id == mode.mode_id
                && room.mode.stage_id == mode.stage_id
                && room.accepts_match()
            {
                room.add_member(uid, profile);
                return reply(json!({"result":0}));
            }
        }
        if rooms.len() >= 1024 {
            return reply(json!({"result":3}));
        }
        insert_room(&mut rooms, uid, profile, mode, address);
        reply(json!({"result":0}))
    }

    pub(crate) fn query(&self, uid: &str, activity: &str, leave: bool) -> Value {
        let rooms = lock(&self.rooms);
        let Some(room) = find_member(&rooms, uid) else {
            return reply(json!({"result":2,"team":null,"playerCnt":0,"info":""}));
        };
        let mut room = lock(&room);
        if room.mode.is_room || room.mode.activity_id != activity {
            return reply(json!({"result":2,"team":null,"playerCnt":0,"info":""}));
        }
        let count = room.members.len();
        let (code, team) = if leave {
            if room.has_scene() {
                (4, room.team_info(uid))
            } else {
                room.remove_member(uid);
                (1, Value::Null)
            }
        } else if room.has_scene() {
            (0, room.team_info(uid))
        } else {
            (0, Value::Null)
        };
        reply(json!({"result":code,"team":team,"playerCnt":count,"info":""}))
    }

    pub(crate) fn room_mode(&self, team: &str, activity: &str) -> Option<String> {
        let room = self.room(team)?;
        let room = lock(&room);
        (room.mode.is_room && room.mode.activity_id == activity && !room.expired())
            .then(|| room.mode.mode_id.clone())
    }

    pub(crate) fn join(&self, uid: &str, profile: Value, mode: Mode, team: &str) -> Value {
        let rooms = lock(&self.rooms);
        let Some(room) = rooms.get(team) else {
            return join_reply(3, Value::Null);
        };
        if let Some(other) = find_member(&rooms, uid) {
            if !Arc::ptr_eq(room, &other) {
                return join_reply(1, Value::Null);
            }
        }
        let mut room = lock(room);
        if room.expired()
            || !room.mode.is_room
            || room.mode.activity_id != mode.activity_id
            || room.mode.mode_id != mode.mode_id
        {
            return join_reply(3, Value::Null);
        }
        if !mode.stage_ids.contains(&room.mode.stage_id) {
            return join_reply(5, Value::Null);
        }
        if room.members.contains_key(uid) {
            return join_reply(0, room.team_info(uid));
        }
        if room.has_scene() {
            return join_reply(6, Value::Null);
        }
        if room.members.len() >= room.mode.max_players as usize {
            return join_reply(4, Value::Null);
        }
        room.add_member(uid, profile);
        room.broadcast_team();
        join_reply(0, room.team_info(uid))
    }

    pub(crate) fn scene_mode(&self, scene: &str, activity: &str, uid: &str) -> Option<Mode> {
        for room in lock(&self.rooms).values() {
            let room = lock(room);
            if room.mode.activity_id == activity
                && room.scene_id() == Some(scene)
                && room.valid_scene_member(uid)
            {
                return Some(room.mode.clone());
            }
        }
        None
    }

    pub(crate) fn outcome(&self, scene: &str, uid: &str) -> Option<Value> {
        lock(&self.rooms)
            .values()
            .find_map(|room| lock(room).outcome(scene, uid))
    }

    fn room(&self, team: &str) -> Option<Arc<Mutex<Room>>> {
        lock(&self.rooms).get(team).cloned()
    }

    fn scene(&self, scene: &str) -> Option<Arc<Mutex<Room>>> {
        lock(&self.rooms)
            .values()
            .find_map(|room| (lock(room).scene_id() == Some(scene)).then(|| Arc::clone(room)))
    }

    fn tick(&self) -> Vec<Outcome> {
        let rooms: Vec<_> = lock(&self.rooms).values().cloned().collect();
        let mut outcomes = Vec::new();
        let mut expired = Vec::new();
        for room in rooms {
            let mut room = lock(&room);
            room.tick(Instant::now());
            outcomes.extend(room.pending_outcomes());
            if room.expired() {
                expired.push(room.id.clone());
            }
        }
        if !expired.is_empty() {
            let mut rooms = lock(&self.rooms);
            for id in expired {
                rooms.remove(&id);
            }
        }
        outcomes
    }

    fn complete_outcome(&self, room_id: &str, scene: &str, uid: &str, saved: bool) {
        if let Some(room) = self.room(room_id) {
            lock(&room).complete_outcome(scene, uid, saved);
        }
    }
}

fn insert_room(
    rooms: &mut Rooms,
    uid: &str,
    profile: Value,
    mode: Mode,
    address: String,
) -> Arc<Mutex<Room>> {
    let id = loop {
        let candidate = format!("{:08}", OsRng.gen_range(0..100_000_000u32));
        if !rooms.contains_key(&candidate) {
            break candidate;
        }
    };
    let mut room = Room::new(id.clone(), uid.to_owned(), mode, address);
    room.add_member(uid, profile);
    let room = Arc::new(Mutex::new(room));
    rooms.insert(id, Arc::clone(&room));
    room
}

fn find_member(rooms: &Rooms, uid: &str) -> Option<Arc<Mutex<Room>>> {
    rooms.values().find_map(|room| {
        let current = lock(room);
        (!current.expired() && current.contains_active(uid)).then(|| Arc::clone(room))
    })
}

fn join_reply(code: u8, team: Value) -> Value {
    reply(json!({"result":code, "team":team}))
}

pub(crate) fn reply(mut body: Value) -> Value {
    body["playerDataDelta"] = json!({"modified":{},"deleted":{}});
    body
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

fn random_token() -> String {
    format!(
        "{:032x}",
        (u128::from(OsRng.next_u64()) << 64) | u128::from(OsRng.next_u64())
    )
}

pub async fn bind(ip: IpAddr, configured: Option<&str>) -> io::Result<TcpListener> {
    match configured {
        Some(configured) => TcpListener::bind(configured).await,
        None => match TcpListener::bind(SocketAddr::new(ip, 8543)).await {
            Ok(listener) => Ok(listener),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                TcpListener::bind(SocketAddr::new(ip, 0)).await
            }
            Err(error) => Err(error),
        },
    }
}

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    tracing::info!(listen = %listener.local_addr()?, "EnemyDuel TCP listening");
    let clients = Arc::new(Semaphore::new(512));
    let commits = Arc::new(Semaphore::new(64));
    let mut tick = time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            result = listener.accept() => {
                let (stream, peer) = result?;
                let Ok(permit) = Arc::clone(&clients).try_acquire_owned() else { continue };
                let state = Arc::clone(&state);
                tasks.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection(stream, &state).await {
                        tracing::debug!(%peer, %error, "EnemyDuel connection closed");
                    }
                });
            }
            _ = tick.tick() => {
                for outcome in state.enemy_duel().tick() {
                    let Ok(permit) = Arc::clone(&commits).try_acquire_owned() else {
                        state.enemy_duel().complete_outcome(&outcome.room_id, &outcome.scene_id, &outcome.uid, false);
                        continue;
                    };
                    let state = Arc::clone(&state);
                    tasks.spawn(async move {
                        let _permit = permit;
                        let response = record_outcome(&state, clock.server_time_seconds(), &outcome.uid, outcome.data).await;
                        state.enemy_duel().complete_outcome(
                            &outcome.room_id,
                            &outcome.scene_id,
                            &outcome.uid,
                            matches!(response, Some(Ok(_))),
                        );
                    });
                }
            }
            _ = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

pub(crate) async fn record_outcome(
    state: &ServerState,
    now: i64,
    uid: &str,
    data: Value,
) -> Option<dtnext_shard::ShardResult> {
    let (reply, response) = oneshot::channel();
    state
        .handle_for(uid)
        .send(ShardRequest::EnemyDuelCommand {
            uid: uid.to_owned(),
            now,
            action: "recordMulti".to_owned(),
            args: data,
            reply,
        })
        .ok()?;
    time::timeout(Duration::from_secs(5), response)
        .await
        .ok()?
        .ok()
}

struct Session {
    id: u64,
    room: Arc<Mutex<Room>>,
    uid: String,
    battle: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        lock(&self.room).disconnect(&self.uid, self.id, self.battle);
    }
}

fn set_session(
    session: &mut Option<Session>,
    id: u64,
    room: Arc<Mutex<Room>>,
    uid: String,
    battle: bool,
) {
    if session
        .as_ref()
        .is_some_and(|old| old.battle == battle && old.uid == uid && Arc::ptr_eq(&old.room, &room))
    {
        return;
    }
    *session = Some(Session {
        id,
        room,
        uid,
        battle,
    });
}

async fn connection(stream: TcpStream, state: &ServerState) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = stream.into_split();
    let (outgoing, mut messages) = mpsc::channel::<ServerMessage>(128);
    let receiver = async {
        let id = OsRng.next_u64();
        let mut session = None;
        loop {
            let duration = Duration::from_secs(if session.is_none() { 10 } else { 30 });
            let Some(message) = time::timeout(duration, codec::read_message(&mut reader))
                .await
                .map_err(io::Error::other)??
            else {
                return Ok(());
            };
            let response = match message {
                ClientMessage::Heartbeat { seq, time } => {
                    Some(ServerMessage::Heartbeat { seq, time })
                }
                ClientMessage::TeamJoin {
                    uid,
                    team_id,
                    token,
                } => {
                    if let Some(room) = state.enemy_duel().room(&team_id) {
                        if lock(&room).attach_team(&uid, &token, id, outgoing.clone()) {
                            set_session(&mut session, id, room, uid, false);
                            continue;
                        }
                    }
                    Some(ServerMessage::TeamJoin {
                        code: 602,
                        reason: String::new(),
                        time: room::wire_now(),
                    })
                }
                ClientMessage::Join {
                    uid,
                    scene_id,
                    token,
                } => {
                    if let Some(room) = state.enemy_duel().scene(&scene_id) {
                        if lock(&room).attach_scene(&uid, &scene_id, &token, id, outgoing.clone()) {
                            set_session(&mut session, id, room, uid, true);
                            continue;
                        }
                    }
                    Some(ServerMessage::Join(codec::Join {
                        code: 102,
                        ..Default::default()
                    }))
                }
                message => {
                    if let Some(s) = &session {
                        lock(&s.room).message(&s.uid, s.id, s.battle, message);
                    }
                    None
                }
            };
            if let Some(response) = response {
                if outgoing.try_send(response).is_err() {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "EnemyDuel output queue full",
                    ));
                }
            }
        }
    };
    let sender = async {
        while let Some(message) = messages.recv().await {
            let frame = message.encode()?;
            time::timeout(
                Duration::from_secs(5),
                codec::write_frame(&mut writer, &frame),
            )
            .await
            .map_err(io::Error::other)??;
        }
        Ok(())
    };
    tokio::select! {
        result = receiver => result,
        result = sender => result,
    }
}
