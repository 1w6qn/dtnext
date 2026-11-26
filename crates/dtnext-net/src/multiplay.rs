mod room;
mod scene;
mod wire;

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dtnext_core::Clock;
use dtnext_rules::multiplay::{Action, ID};
use dtnext_shard::ShardRequest;
use rand::{rngs::OsRng, seq::SliceRandom, Rng, RngCore};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Notify, Semaphore};
use tokio::time::{self, Instant};

use crate::{autochess::codec::Frame, ServerState};
use room::{Room, Seat};
use wire::Message;

const MAX_ROOMS: usize = 1024;
const MATCH_WAIT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub(crate) struct BattleStart {
    pub scene_id: String,
    pub stage_id: String,
    pub partner_uid: String,
    pub started_at: i64,
}

struct Delivery {
    room: String,
    scene: String,
    uid: String,
    args: Value,
}

struct Queued {
    profile: Value,
    address: String,
    choices: Vec<(String, i32)>,
    expires: Instant,
}

#[derive(Default)]
struct Lobby {
    rooms: BTreeMap<String, Room>,
    queue: BTreeMap<String, Queued>,
}

#[derive(Default)]
pub struct Gateway {
    address: Option<(u16, Option<String>)>,
    lobby: Mutex<Lobby>,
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
        if let Ok(ip) = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
        {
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

    fn lobby(&self) -> MutexGuard<'_, Lobby> {
        self.lobby.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn create(
        &self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        stage: &str,
        position: i32,
        public: bool,
    ) -> Value {
        if activity != ID || !matches!(position, 1 | 2) {
            return team_reply(3, Value::Null);
        }
        let mut lobby = self.lobby();
        if let Some(room) = lobby.rooms.values().find(|room| room.contains(uid)) {
            return if room.owner == uid
                && !room.matched
                && room.stage == stage
                && room.scene.is_none()
            {
                team_reply(0, room.ticket_for(uid))
            } else {
                team_reply(3, Value::Null)
            };
        }
        if lobby.rooms.len() >= MAX_ROOMS {
            return team_reply(2, Value::Null);
        }
        lobby.queue.remove(uid);
        let id = lobby.room_id();
        let room = Room::new(
            id.clone(),
            uid,
            address,
            stage.to_owned(),
            position,
            profile,
            public,
            false,
        );
        let reply = team_reply(0, room.ticket_for(uid));
        lobby.rooms.insert(id, room);
        reply
    }

    pub(crate) fn join(
        &self,
        uid: &str,
        activity: &str,
        team: &str,
        profile: Value,
        eligible: &Value,
    ) -> Value {
        let mut lobby = self.lobby();
        if activity != ID
            || lobby
                .rooms
                .iter()
                .any(|(id, room)| id != team && room.contains(uid))
        {
            return team_reply(1, Value::Null);
        }
        let Some(room) = lobby.rooms.get_mut(team).filter(|room| !room.matched) else {
            return team_reply(3, Value::Null);
        };
        if room.contains(uid) {
            return team_reply(0, room.ticket_for(uid));
        }
        if room.scene.is_some() || room.members.len() != 1 {
            return team_reply(6, Value::Null);
        }
        if eligible[&room.stage]["unlocked"] != true {
            return team_reply(5, Value::Null);
        }
        if eligible[&room.stage]["hasSquad"] != true {
            return team_reply(4, Value::Null);
        }
        room.add(uid, profile);
        let reply = team_reply(0, room.ticket_for(uid));
        lobby.queue.remove(uid);
        reply
    }

    pub(crate) fn queue(
        &self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        pairs: &Value,
    ) -> Value {
        let mut choices: Vec<_> = pairs
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|pair| {
                let stage = pair["stage"].as_str()?.to_owned();
                let pos = pair["position"].as_i64()?;
                matches!(pos, 1 | 2).then_some((stage, pos as i32))
            })
            .collect();
        choices.sort_unstable();
        choices.dedup();
        if activity != ID || choices.is_empty() {
            return json!({"result":1});
        }
        let mut lobby = self.lobby();
        if let Some(room) = lobby.rooms.values().find(|room| room.contains(uid)) {
            return json!({"result": i32::from(!room.matched)});
        }
        if lobby.rooms.len() >= MAX_ROOMS || lobby.queue.len() >= MAX_ROOMS {
            return json!({"result":2});
        }
        let opponent = lobby
            .queue
            .iter()
            .filter(|(other, entry)| other.as_str() != uid && Instant::now() < entry.expires)
            .filter_map(|(other, entry)| {
                let common: Vec<_> = choices
                    .iter()
                    .filter(|(stage, pos)| {
                        entry.choices.iter().any(|(their_stage, their_pos)| {
                            their_stage == stage && their_pos != pos
                        })
                    })
                    .collect();
                common
                    .choose(&mut OsRng)
                    .map(|pair| (entry.expires, other.clone(), (*pair).clone()))
            })
            .min_by_key(|(expires, _, _)| *expires);
        if let Some((_, other, (stage, pos))) = opponent {
            let opponent = lobby
                .queue
                .remove(&other)
                .expect("matched queue entry exists");
            lobby.queue.remove(uid);
            let id = lobby.room_id();
            let mut room = Room::new(
                id.clone(),
                &other,
                opponent.address,
                stage,
                3 - pos,
                opponent.profile,
                false,
                true,
            );
            room.add(uid, profile);
            lobby.rooms.insert(id, room);
        } else {
            lobby.queue.insert(
                uid.to_owned(),
                Queued {
                    profile,
                    address,
                    choices,
                    expires: Instant::now() + MATCH_WAIT,
                },
            );
        }
        json!({"result":0})
    }

    pub(crate) fn query(&self, uid: &str, activity: &str, leave: bool) -> Value {
        let mut lobby = self.lobby();
        if activity != ID {
            return team_reply(1, Value::Null);
        }
        if leave {
            lobby.queue.remove(uid);
            lobby.rooms.retain(|_, room| {
                if room.matched && room.contains(uid) && room.scene.is_none() {
                    room.close();
                }
                !room.closed
            });
            return team_reply(0, Value::Null);
        }
        if let Some(room) = lobby
            .rooms
            .values()
            .find(|room| room.matched && room.contains(uid))
        {
            return team_reply(0, room.ticket_for(uid));
        }
        team_reply(
            if lobby.queue.contains_key(uid) { 0 } else { 2 },
            Value::Null,
        )
    }

    pub(crate) fn friend_teams(&self, activity: &str, friends: &[String]) -> Value {
        let lobby = self.lobby();
        let list: Vec<_> = lobby
            .rooms
            .values()
            .filter(|room| {
                activity == ID
                    && room.public
                    && room.scene.is_none()
                    && room.members.len() == 1
                    && friends.contains(&room.owner)
            })
            .map(Room::friend_item)
            .collect();
        json!(list)
    }

    pub(crate) fn start_battle(
        &self,
        uid: &str,
        activity: &str,
        scene: &str,
    ) -> Option<BattleStart> {
        let lobby = self.lobby();
        if activity != ID {
            return None;
        }
        lobby.rooms.values().find_map(|room| {
            room.scene
                .as_ref()
                .filter(|battle| battle.id == scene)?
                .start_for(uid)
        })
    }

    fn connect(
        &self,
        binding: &Binding<'_>,
        target: &str,
        token: &str,
        seat: Seat,
        now: i64,
    ) -> Option<String> {
        let mut lobby = self.lobby();
        let room = if binding.battle {
            lobby
                .rooms
                .values_mut()
                .find(|room| room.scene.as_ref().is_some_and(|scene| scene.id == target))?
        } else {
            lobby.rooms.get_mut(target)?
        };
        room.connect(&binding.uid, token, binding.battle, seat, now)
            .ok()?;
        Some(room.id.clone())
    }

    fn disconnect(&self, binding: &Binding<'_>) {
        if let Some(room) = self.lobby().rooms.get_mut(&binding.room) {
            room.disconnect(&binding.uid, binding.id, binding.battle);
        }
    }

    fn message(&self, binding: &Binding<'_>, message: Message, now: i64) -> io::Result<()> {
        let mut lobby = self.lobby();
        let room = lobby
            .rooms
            .get_mut(&binding.room)
            .ok_or_else(wire::invalid)?;
        room.message(&binding.uid, binding.id, binding.battle, message, now)
    }

    fn tick(&self, now: i64, limit: usize) -> Vec<Delivery> {
        let mut lobby = self.lobby();
        lobby
            .queue
            .retain(|_, entry| Instant::now() < entry.expires);
        let mut deliveries = Vec::new();
        lobby.rooms.retain(|id, room| {
            room.tick(now);
            if let Some(scene) = room.scene.as_mut() {
                scene.deliveries(id, room.matched, &mut deliveries, limit);
            }
            !room.closed
        });
        deliveries
    }

    fn delivered(&self, delivery: &Delivery, success: bool) {
        if let Some(scene) = self
            .lobby()
            .rooms
            .get_mut(&delivery.room)
            .and_then(|room| room.scene.as_mut())
            .filter(|scene| scene.id == delivery.scene)
        {
            scene.delivered(&delivery.uid, success);
        }
    }
}

impl Lobby {
    fn room_id(&self) -> String {
        loop {
            let id = OsRng.gen_range(10_000_000..100_000_000).to_string();
            if !self.rooms.contains_key(&id) {
                return id;
            }
        }
    }
}

fn team_reply(result: i32, team: Value) -> Value {
    json!({"result":result,"team":team})
}

fn token() -> String {
    let mut bytes = [0_u8; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
}

pub async fn bind(ip: IpAddr, configured: Option<&str>) -> io::Result<TcpListener> {
    match configured {
        Some(address) => TcpListener::bind(address).await,
        None => TcpListener::bind(SocketAddr::new(ip, 0)).await,
    }
}

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    tracing::info!(listen = %listener.local_addr()?, "Multiplay TCP listening");
    let clients = Arc::new(Semaphore::new(512));
    let commits = Arc::new(Semaphore::new(32));
    let mut tick = time::interval(Duration::from_millis(50));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (socket, peer) = accepted?;
                let Ok(permit) = Arc::clone(&clients).try_acquire_owned() else {continue};
                let state = Arc::clone(&state);
                tasks.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection(socket, state.multiplay(), clock).await {
                        tracing::debug!(%error, %peer, "Multiplay connection closed");
                    }
                });
            }
            _ = tick.tick() => {
                let now = clock.server_time_seconds();
                for delivery in state.multiplay().tick(now, commits.available_permits()) {
                    let Ok(permit) = Arc::clone(&commits).try_acquire_owned() else {
                        state.multiplay().delivered(&delivery, false);
                        continue;
                    };
                    let state = Arc::clone(&state);
                    tasks.spawn(async move {
                        let _permit = permit;
                        let (reply, response) = oneshot::channel();
                        let sent = state.handle_for(&delivery.uid).send(ShardRequest::Multiplay {
                            uid:delivery.uid.clone(), now, action:Action::RecordOutcome,
                            args:delivery.args.clone(), reply,
                        }).is_ok();
                        let success = sent && matches!(
                            time::timeout(Duration::from_secs(5), response).await, Ok(Ok(Ok(_)))
                        );
                        state.multiplay().delivered(&delivery, success);
                    });
                }
            }
            _ = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

struct Binding<'a> {
    gateway: &'a Gateway,
    room: String,
    uid: String,
    id: u64,
    battle: bool,
}

impl Drop for Binding<'_> {
    fn drop(&mut self) {
        self.gateway.disconnect(self);
    }
}

async fn connection(socket: TcpStream, gateway: &Gateway, clock: Clock) -> io::Result<()> {
    socket.set_nodelay(true)?;
    let (mut reader, mut writer) = socket.into_split();
    let (send, mut receive) = mpsc::channel::<Frame>(96);
    let close = Arc::new(Notify::new());
    let read = async {
        let mut attached: Option<Binding<'_>> = None;
        loop {
            let timeout = Duration::from_secs(if attached.is_some() { 30 } else { 10 });
            let Some(message) = time::timeout(timeout, wire::read(&mut reader)).await?? else {
                return Ok(());
            };
            let now = clock.server_time_seconds();
            let (uid, target, token, battle) = match message {
                Message::Heartbeat(body) => {
                    send.try_send(wire::heartbeat(body))
                        .map_err(|_| wire::invalid())?;
                    continue;
                }
                Message::TeamJoin {
                    uid,
                    team_id,
                    token,
                    squad,
                } if attached.is_none() => {
                    if squad.len() > 32 * 1024 {
                        return Err(wire::invalid());
                    }
                    (uid, team_id, token, false)
                }
                Message::SceneJoin {
                    uid,
                    scene_id,
                    token,
                } if attached.is_none() => (uid, scene_id, token, true),
                message => {
                    let binding = attached.as_ref().ok_or_else(wire::invalid)?;
                    gateway.message(binding, message, now)?;
                    continue;
                }
            };
            let mut binding = Binding {
                gateway,
                room: String::new(),
                uid,
                id: OsRng.next_u64(),
                battle,
            };
            let seat = Seat {
                id: binding.id,
                send: send.clone(),
                close: Arc::clone(&close),
            };
            if let Some(room) = gateway.connect(&binding, &target, &token, seat, now) {
                binding.room = room;
                attached = Some(binding);
            } else {
                let frame = if battle {
                    wire::scene_join(&wire::SceneStatus {
                        code: 102,
                        create_ts: 0,
                        force_end_ts: 0,
                        new_token: "",
                        stage_id: "",
                        stage_seed: 0,
                        users: &[],
                    })?
                } else {
                    wire::team_join(602, "")?
                };
                send.try_send(frame).map_err(|_| wire::invalid())?;
            }
        }
    };
    let write = async {
        while let Some(frame) = receive.recv().await {
            time::timeout(Duration::from_secs(5), wire::write(&mut writer, &frame)).await??;
        }
        Ok(())
    };
    tokio::select! {
        result = read => result,
        result = write => result,
        _ = close.notified() => Err(wire::invalid()),
    }
}
