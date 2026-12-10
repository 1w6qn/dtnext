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
use dtnext_shard::{ShardRequest, multiplay_room::Lobby as RoomRuntime};
use rand::{RngCore, rngs::OsRng};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::time::{self};

use crate::{ServerState, autochess::codec::Frame};
use room::{Room, Seat};
use wire::Message;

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

#[derive(Default)]
struct Lobby {
    runtime: RoomRuntime,
    rooms: BTreeMap<String, Room>,
}

impl Lobby {
    fn project_membership(&mut self) {
        for (id, state) in self.runtime.rooms_mut() {
            // HTTP membership commands do not start scenes. The runtime emits
            // status/kick effects; frame encoding and queueing stay in net.
            let _ = self.rooms.entry(id.clone()).or_default().flush(state, None);
        }
    }

    fn prune(&mut self) {
        self.runtime.prune();
        self.rooms
            .retain(|id, _| self.runtime.rooms().contains_key(id));
    }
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
        let mut lobby = self.lobby();
        let result = lobby
            .runtime
            .create(uid, activity, address, profile, stage, position, public);
        lobby.project_membership();
        result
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
        let result = lobby.runtime.join(uid, activity, team, profile, eligible);
        lobby.project_membership();
        result
    }

    pub(crate) fn queue(
        &self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        pairs: &Value,
    ) -> Value {
        let mut lobby = self.lobby();
        let result = lobby.runtime.queue(uid, activity, address, profile, pairs);
        lobby.project_membership();
        result
    }

    pub(crate) fn query(&self, uid: &str, activity: &str, leave: bool) -> Value {
        let mut lobby = self.lobby();
        let result = lobby.runtime.query(uid, activity, leave);
        lobby.project_membership();
        if activity == ID && leave {
            lobby.prune();
        }
        result
    }

    pub(crate) fn friend_teams(&self, activity: &str, friends: &[String]) -> Value {
        self.lobby().runtime.friend_teams(activity, friends)
    }

    pub(crate) fn start_battle(
        &self,
        uid: &str,
        activity: &str,
        scene: &str,
    ) -> Option<BattleStart> {
        if activity != ID {
            return None;
        }
        self.lobby().rooms.values().find_map(|room| {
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
        let id = if binding.battle {
            lobby
                .rooms
                .iter()
                .find(|(_, room)| room.scene.as_ref().is_some_and(|scene| scene.id == target))?
                .0
                .clone()
        } else {
            target.to_owned()
        };
        let Lobby { runtime, rooms } = &mut *lobby;
        let state = runtime.rooms_mut().get_mut(&id)?;
        rooms
            .get_mut(&id)?
            .connect(state, &binding.uid, token, binding.battle, seat, now)
            .ok()?;
        Some(id)
    }

    fn disconnect(&self, binding: &Binding<'_>) {
        let mut lobby = self.lobby();
        let Lobby { runtime, rooms } = &mut *lobby;
        if let (Some(state), Some(room)) = (
            runtime.rooms_mut().get_mut(&binding.room),
            rooms.get_mut(&binding.room),
        ) {
            room.disconnect(state, &binding.uid, binding.id, binding.battle);
            let _ = room.flush(state, None);
        }
    }

    fn message(&self, binding: &Binding<'_>, message: Message, now: i64) -> io::Result<()> {
        let mut lobby = self.lobby();
        let Lobby { runtime, rooms } = &mut *lobby;
        let state = runtime
            .rooms_mut()
            .get_mut(&binding.room)
            .ok_or_else(wire::invalid)?;
        rooms
            .get_mut(&binding.room)
            .ok_or_else(wire::invalid)?
            .message(
                state,
                &binding.uid,
                binding.id,
                binding.battle,
                message,
                now,
            )
    }

    fn tick(&self, now: i64, limit: usize) -> Vec<Delivery> {
        let mut lobby = self.lobby();
        let Lobby { runtime, rooms } = &mut *lobby;
        runtime.expire_queue();
        let mut deliveries = Vec::new();
        for (id, state) in runtime.rooms_mut() {
            let room = rooms.entry(id.clone()).or_default();
            room.tick(state, now);
            if let Some(scene) = room.scene.as_mut() {
                scene.deliveries(id, state.matched(), &mut deliveries, limit);
            }
        }
        lobby.prune();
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

fn token() -> String {
    let mut bytes = [0_u8; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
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
                        let request = state.handle_for(&delivery.uid).request(|reply| ShardRequest::Multiplay {
                            uid:delivery.uid.clone(), now, action:Action::RecordOutcome,
                            args:delivery.args.clone(), reply,
                        });
                        let success = matches!(
                            time::timeout(Duration::from_secs(5), request).await, Ok(Ok(Ok(_)))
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
