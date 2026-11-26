mod room;
mod wire;

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dtnext_core::Clock;
use dtnext_rules::multiplay_v3::Action;
use dtnext_rules::multiplay_verify2;
use dtnext_shard::ShardRequest;
use rand::{rngs::OsRng, seq::SliceRandom, RngCore};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Semaphore};
use tokio::time;

use crate::autochess::codec::Frame;
use crate::state::ServerState;
use room::{Room, Seat};
use wire::Message;

const MATCH_TIMEOUT: Duration = Duration::from_secs(120);
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_ROOMS: usize = 1024;
const VERIFY2_TOKEN_PREFIX: &str = "v2.";

#[derive(Clone)]
pub(crate) struct BattleStart {
    pub scene_id: String,
    pub stage_id: String,
    pub mode_id: String,
    pub partner_uid: String,
    pub reverse: bool,
    pub mentor: bool,
    pub photo_players: Value,
    pub random_stage: bool,
}

pub(crate) struct BattleFinish {
    pub battle: BattleStart,
    pub outcome: Value,
}

struct Outcome {
    room_id: String,
    activity_id: String,
    uid: String,
    now: i64,
    finish: BattleFinish,
}

#[derive(Default)]
pub struct Gateway {
    address: Option<(u16, Option<String>)>,
    rooms: Mutex<BTreeMap<String, Room>>,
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
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return None;
        }
        Some(format!("{host}:{port}"))
    }

    fn rooms(&self) -> MutexGuard<'_, BTreeMap<String, Room>> {
        self.rooms.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn create(
        &self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        stages: BTreeMap<String, Vec<String>>,
    ) -> Value {
        let mut rooms = self.rooms();
        if let Some(room) = rooms.values().find(|room| room.members.contains_key(uid)) {
            let owns_room = !room.matching && room.activity == activity && room.owner == uid;
            return if owns_room {
                team_reply(0, room.team_info(uid))
            } else {
                team_reply(1, Value::Null)
            };
        }
        if rooms.len() >= MAX_ROOMS || !stages.values().any(|stages| !stages.is_empty()) {
            return team_reply(3, Value::Null);
        }
        let room = Room::new(uid, activity, address, profile, stages, false, 0, false);
        let result = team_reply(0, room.team_info(uid));
        rooms.insert(room.id.clone(), room);
        result
    }

    pub(crate) fn join(
        &self,
        uid: &str,
        activity: &str,
        team: &str,
        profile: Value,
        stages: BTreeMap<String, Vec<String>>,
    ) -> Value {
        let mut rooms = self.rooms();
        if rooms
            .iter()
            .any(|(id, room)| id != team && room.members.contains_key(uid))
        {
            return team_reply(1, Value::Null);
        }
        let Some(room) = rooms
            .get_mut(team)
            .filter(|room| room.activity == activity && !room.matching)
        else {
            return team_reply(3, Value::Null);
        };
        if !room.members.contains_key(uid) {
            if room.members.len() != 1 || room.phase != room::PREPARE {
                return team_reply(4, Value::Null);
            }
            if !room.restrict_stages(&stages) {
                return team_reply(3, Value::Null);
            }
            room.add(uid, profile);
        }
        team_reply(0, room.team_info(uid))
    }

    pub(crate) fn queue(
        &self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        mut stages: BTreeMap<String, Vec<String>>,
        option: &Value,
    ) -> Value {
        let mut rooms = self.rooms();
        let verify2 = activity == multiplay_verify2::ID;
        if verify2 {
            rooms.retain(|_, room| {
                !(room.activity == activity && room.matching && room.members.len() == 1
                    && room.members.contains_key(uid) && room.created.elapsed() >= MATCH_TIMEOUT)
            });
        }
        if let Some(room) = rooms.values().find(|room| room.members.contains_key(uid)) {
            return json!({"result": if room.matching && room.activity == activity {0} else {1}});
        }
        let Some(modes) = option["modeList"].as_array() else {
            return json!({"result":1});
        };
        stages.retain(|mode, candidates| {
            !candidates.is_empty() && modes.iter().any(|value| value == mode.as_str())
        });
        if stages.is_empty() {
            return json!({"result":1});
        }
        let mentor = option["mentorType"].as_i64().unwrap_or(0);
        let reverse = option["reverse"].as_i64() == Some(1);
        for room in rooms.values_mut().filter(|room| {
            room.matching
                && room.activity == activity
                && room.members.len() == 1
                && room.created.elapsed() < MATCH_TIMEOUT
                && room.reverse == reverse
                && if verify2 {
                    room.mentor == 0 || mentor == 0
                } else {
                    (room.mentor == 0 && mentor == 0)
                        || (room.mentor == 1 && mentor == 2)
                        || (room.mentor == 2 && mentor == 1)
                }
        }) {
            let shared = room
                .stages
                .iter()
                .flat_map(|(mode, candidates)| {
                    candidates
                        .iter()
                        .filter(|stage| stages.get(mode).is_some_and(|other| other.contains(stage)))
                        .map(|stage| (mode.clone(), stage.clone()))
                })
                .collect::<Vec<_>>();
            if let Some((mode, stage)) = shared.choose(&mut OsRng) {
                room.mode.clone_from(mode);
                room.stage.clone_from(stage);
                if verify2 {
                    room.set_random_difficulty();
                }
                room.add(uid, profile);
                room.pair();
                room.mentor_uid = match mentor {
                    1 => uid.to_owned(),
                    0 if verify2 && room.mentor == 1 => room.owner.clone(),
                    2 => room.owner.clone(),
                    _ => String::new(),
                };
                return json!({"result":0});
            }
        }
        if rooms.len() >= MAX_ROOMS {
            return json!({"result":3});
        }
        let room = Room::new(
            uid, activity, address, profile, stages, true, mentor, reverse,
        );
        rooms.insert(room.id.clone(), room);
        json!({"result":0})
    }

    pub(crate) fn query(&self, uid: &str, activity: &str, leave: bool) -> Value {
        let mut rooms = self.rooms();
        let Some(room) = rooms.values_mut().find(|room| {
            room.matching && room.activity == activity && room.members.contains_key(uid)
        }) else {
            return team_reply(2, Value::Null);
        };
        if activity == multiplay_verify2::ID {
            if room.members.len() == 2 {
                return team_reply(if leave { 4 } else { 0 }, room.team_info(uid));
            }
            if leave || room.created.elapsed() >= MATCH_TIMEOUT {
                room.members.remove(uid);
                return team_reply(if leave { 0 } else { 3 }, Value::Null);
            }
            return team_reply(0, Value::Null);
        }
        if room.members.len() == 2 {
            return team_reply(0, room.team_info(uid));
        }
        if leave || room.created.elapsed() >= MATCH_TIMEOUT {
            room.members.remove(uid);
            return team_reply(if leave { 1 } else { 2 }, Value::Null);
        }
        team_reply(0, Value::Null)
    }

    pub(crate) fn start_battle(
        &self,
        uid: &str,
        activity: &str,
        scene: &str,
    ) -> Option<BattleStart> {
        self.rooms().values().find_map(|room| {
            let scene = room.scenes.iter().find(|entry| entry.id == scene)?;
            (room.activity == activity)
                .then(|| scene.battle(uid))
                .flatten()
        })
    }

    pub(crate) fn finish_battle(&self, uid: &str, activity: &str) -> Option<BattleFinish> {
        self.rooms()
            .values()
            .filter(|room| room.activity == activity)
            .flat_map(|room| &room.scenes)
            .filter(|scene| scene.players.contains_key(uid))
            .max_by_key(|scene| scene.created)
            .and_then(|scene| scene.finish(uid))
    }

    pub(crate) fn room_for_invite(&self, uid: &str, activity: &str) -> Option<String> {
        self.rooms()
            .values()
            .find(|room| {
                room.owner == uid
                    && room.activity == activity
                    && !room.matching
                    && room.phase == room::PREPARE
                    && room.members.len() == 1
                    && room.remaining().is_some()
            })
            .map(|room| room.id.clone())
    }

    pub(crate) fn room_presence(&self, uid: &str, activity: &str) -> Option<i64> {
        self.rooms()
            .values()
            .find(|room| room.activity == activity && room.members.contains_key(uid))
            .and_then(Room::remaining)
            .map(|remaining| remaining.as_secs().max(1) as i64)
    }

    fn connect(
        &self,
        uid: &str,
        id: &str,
        token: &str,
        battle: bool,
        seat: Seat,
        now: i64,
    ) -> Option<(String, bool)> {
        let mut rooms = self.rooms();
        let room = if battle {
            rooms
                .values_mut()
                .find(|room| room.scenes.last().is_some_and(|scene| scene.id == id))?
        } else {
            rooms.get_mut(id)?
        };
        if battle {
            room.connect_scene(uid, token, seat, now)?;
        } else {
            room.connect_room(uid, token, seat, now)?;
        }
        Some((room.id.clone(), room.verify2()))
    }

    fn disconnect(&self, session: &Session<'_>) {
        if let Some(room) = self.rooms().get_mut(&session.room) {
            room.disconnect(&session.uid, session.id, session.battle);
        }
    }

    fn handle(&self, session: &Session<'_>, message: Message, now: i64) -> io::Result<()> {
        let mut rooms = self.rooms();
        let room = rooms.get_mut(&session.room).ok_or_else(wire::invalid)?;
        if session.battle {
            room.battle_message(&session.uid, session.id, message, now)
        } else {
            room.team_message(&session.uid, session.id, message, now)
        }
    }

    fn tick(&self, now: i64) {
        self.rooms().retain(|_, room| {
            room.tick(now);
            room.keep()
        });
    }

    fn outcomes(&self, limit: usize) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        if limit == 0 {
            return outcomes;
        }
        for room in self.rooms().values_mut() {
            for scene in &mut room.scenes {
                for (uid, now, finish) in scene.outcomes(limit - outcomes.len()) {
                    outcomes.push(Outcome {
                        room_id: room.id.clone(),
                        activity_id: room.activity.clone(),
                        uid,
                        now,
                        finish,
                    });
                }
                if outcomes.len() == limit {
                    return outcomes;
                }
            }
        }
        outcomes
    }

    fn outcome_delivered(&self, outcome: &Outcome, recorded: bool) {
        let mut rooms = self.rooms();
        if let Some(scene) = rooms.get_mut(&outcome.room_id).and_then(|room| {
            room.scenes
                .iter_mut()
                .find(|scene| scene.id == outcome.finish.battle.scene_id)
        }) {
            scene.delivered(&outcome.uid, recorded);
        }
    }
}

fn team_reply(result: i32, team: Value) -> Value {
    json!({"result":result,"team":team})
}

fn ticket() -> String {
    let mut bytes = [0_u8; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
}

fn seat_token(verify2: bool) -> String {
    let token = ticket();
    if verify2 { format!("{VERIFY2_TOKEN_PREFIX}{token}") } else { token }
}

pub async fn bind(ip: IpAddr, configured: Option<&str>) -> io::Result<TcpListener> {
    match configured {
        Some(configured) => TcpListener::bind(configured).await,
        None => match TcpListener::bind(SocketAddr::new(ip, 8544)).await {
            Ok(listener) => Ok(listener),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                TcpListener::bind(SocketAddr::new(ip, 0)).await
            }
            Err(error) => Err(error),
        },
    }
}

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    tracing::info!(listen = %listener.local_addr()?, "Multiplay TCP listening");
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
                let clock = clock.clone();
                tasks.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection(stream, state.multiplay_v3(), clock).await {
                        tracing::debug!(%peer, %error, "Multiplay connection closed");
                    }
                });
            }
            _ = tick.tick() => {
                let gateway = state.multiplay_v3();
                gateway.tick(clock.server_time_seconds());
                for outcome in gateway.outcomes(commits.available_permits()) {
                    let Ok(permit) = Arc::clone(&commits).try_acquire_owned() else {
                        gateway.outcome_delivered(&outcome, false);
                        continue;
                    };
                    let state = Arc::clone(&state);
                    tasks.spawn(async move {
                        let _permit = permit;
                        let recorded = persist_outcome(&state, &outcome).await;
                        state.multiplay_v3().outcome_delivered(&outcome, recorded);
                    });
                }
            },
            _ = tasks.join_next(), if !tasks.is_empty() => {},
        }
    }
}

async fn persist_outcome(state: &ServerState, outcome: &Outcome) -> bool {
    let battle = &outcome.finish.battle;
    let is_friend = state
        .social()
        .read(|social| social.has_friend(&outcome.uid, &battle.partner_uid));
    let (reply, response) = oneshot::channel();
    let request = if outcome.activity_id == multiplay_verify2::ID {
        ShardRequest::MultiplayVerify2 {
            uid: outcome.uid.clone(),
            now: outcome.now,
            action: multiplay_verify2::Action::RecordOutcome,
            args: json!({"activityId":outcome.activity_id,"sceneId":battle.scene_id,
                "outcome":outcome.finish.outcome,"isFriend":is_friend}),
            reply,
        }
    } else {
        ShardRequest::MultiplayV3 {
            uid: outcome.uid.clone(),
            now: outcome.now,
            action: Action::RecordOutcome,
            args: json!({
                "activityId":outcome.activity_id,
                "sceneId":battle.scene_id,
                "outcome":outcome.finish.outcome,
                "photoPlayers":battle.photo_players,
                "isFriend":is_friend,
            }),
            reply,
        }
    };
    let sent = state.handle_for(&outcome.uid).send(request);
    if sent.is_err() {
        return false;
    }
    matches!(
        time::timeout(Duration::from_secs(5), response).await,
        Ok(Ok(Ok(_)))
    )
}

struct Session<'a> {
    gateway: &'a Gateway,
    room: String,
    uid: String,
    id: u64,
    battle: bool,
    verify2: bool,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.gateway.disconnect(self);
    }
}

async fn connection(stream: TcpStream, gateway: &Gateway, clock: Clock) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let id = OsRng.next_u64();
    let (mut reader, mut writer) = stream.into_split();
    let (send, mut receive) = mpsc::channel::<Frame>(96);
    let received = async move {
        let mut session: Option<Session<'_>> = None;
        loop {
            let seconds = if session.is_some() { 30 } else { 10 };
            let Some(message) =
                time::timeout(Duration::from_secs(seconds), wire::read(&mut reader, session.as_ref().is_some_and(|session| session.verify2))).await??
            else {
                return Ok(());
            };
            let now = clock.server_time_seconds();
            match message {
                Message::Heartbeat(body) => send
                    .try_send(Frame {
                        message_id: 2,
                        body,
                    })
                    .map_err(|_| wire::invalid())?,
                Message::Join {
                    uid,
                    target,
                    token,
                    battle,
                } if session.is_none() => {
                    let seat = Seat {
                        id,
                        send: send.clone(),
                    };
                    let Some((room, verify2)) = gateway.connect(&uid, &target, &token, battle, seat, now)
                    else {
                        send.try_send(if battle {
                            wire::scene_reject(now, token.starts_with(VERIFY2_TOKEN_PREFIX))?
                        } else {
                            wire::team_join(601, now)?
                        })
                        .map_err(|_| wire::invalid())?;
                        return Ok(());
                    };
                    session = Some(Session {
                        gateway,
                        room,
                        uid,
                        id,
                        battle,
                        verify2,
                    });
                }
                message => {
                    let session = session.as_ref().ok_or_else(wire::invalid)?;
                    gateway.handle(session, message, now)?;
                }
            }
        }
    };
    let sent = async {
        while let Some(frame) = receive.recv().await {
            time::timeout(Duration::from_secs(5), wire::write(&mut writer, frame)).await??;
        }
        Ok(())
    };
    tokio::try_join!(received, sent).map(|_| ())
}
