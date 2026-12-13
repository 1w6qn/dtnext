mod checkpoint;
mod room;
mod scene;
mod wire;

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dtnext_clock::Clock;
use dtnext_match::{Delivery, Preparation, Service, Work};
use dtnext_rules::multiplay::{Action, ID};
use dtnext_shard::player_ops::multiplay::Multiplay;
use rand::{rngs::OsRng, RngCore};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Notify, Semaphore};
use tokio::time::{self};

use crate::{autochess::codec::Frame, ServerState};
use room::{Room, Seat};
use wire::Message;

pub(crate) enum RoomCommand {
    Create {
        uid: String,
        activity: String,
        address: String,
        profile: Value,
        stage: String,
        position: i32,
        public: bool,
    },
    Join {
        uid: String,
        activity: String,
        team: String,
        profile: Value,
        eligible: Value,
    },
    Queue {
        uid: String,
        activity: String,
        address: String,
        profile: Value,
        pairs: Value,
    },
    Query {
        uid: String,
        activity: String,
        leave: bool,
    },
    Friends {
        activity: String,
        friends: Vec<String>,
    },
    Battle {
        uid: String,
        activity: String,
        scene: String,
    },
}
pub(crate) use dtnext_match::BattleStart;

#[derive(Default)]
struct Lobby {
    runtime: Service,
    rooms: BTreeMap<String, Room>,
    digest: Option<[u8; 32]>,
    fenced: bool,
}

impl Lobby {
    fn project_membership(&mut self) {
        let Service { lobby, battles } = &mut self.runtime;
        for (id, state) in lobby.rooms_mut() {
            let _ = self
                .rooms
                .entry(id.clone())
                .or_default()
                .flush(state, battles, None);
        }
    }

    fn prune(&mut self, now: i64) {
        self.runtime.lobby.prune();
        let Service { lobby, battles } = &mut self.runtime;
        self.rooms.retain(|id, room| {
            if lobby.rooms().contains_key(id) {
                return true;
            }
            if let Some(scene) = &room.scene {
                battles.release(&scene.id, now)
            }
            false
        });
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

    /// Configure only during server construction, before admitting connections.
    /// This opens an isolated versioned settlement journal, not a player save.
    pub fn with_outbox(self, path: Option<&Path>) -> anyhow::Result<Self> {
        let mut lobby = self.lobby();
        anyhow::ensure!(
            lobby.rooms.is_empty() && lobby.runtime.battles.is_empty(),
            "cannot replace an active Multiplay outbox"
        );
        lobby.runtime.battles = Service::open(path)?.battles;
        checkpoint::restore(&mut lobby)?;
        if self.address.is_some() {
            lobby.runtime.lobby.rebind_addresses(|old| {
                let (host, _) = old.rsplit_once(':')?;
                self.address(host)
            })?;
        }
        drop(lobby);
        Ok(self)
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

    fn mutate<R>(
        &self,
        completed: Option<&Delivery>,
        f: impl FnOnce(&mut Lobby) -> R,
    ) -> io::Result<R> {
        self.mutate_when(f, |_| completed)
    }

    fn mutate_when<'a, R>(
        &self,
        f: impl FnOnce(&mut Lobby) -> R,
        completion: impl FnOnce(&R) -> Option<&'a Delivery>,
    ) -> io::Result<R> {
        let mut lobby = self.lobby();
        if lobby.fenced {
            return Err(io::Error::other("Multiplay authority is fenced"));
        }
        let persisted = lobby.runtime.battles.checkpoint_enabled();
        let deferred = checkpoint::Deferred::begin(persisted);
        let result = f(&mut lobby);
        if persisted {
            if let Err(error) = checkpoint::save(&mut lobby, completion(&result)) {
                lobby.fenced = true;
                tracing::error!(%error, "Multiplay authority fenced after failed checkpoint");
                return Err(error);
            }
        }
        deferred.publish();
        Ok(result)
    }

    pub(crate) fn dispatch(&self, request: RoomCommand) -> io::Result<Value> {
        use RoomCommand::*;
        if self.address.is_none()
            && matches!(
                request,
                Create { .. } | Join { .. } | Queue { .. } | Query { leave: false, .. }
            )
        {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Multiplay listener unavailable",
            ));
        }
        match request {
            Friends { activity, friends } => {
                let lobby = self.lobby();
                if lobby.fenced {
                    return Err(io::Error::other("Multiplay authority is fenced"));
                }
                Ok(lobby.runtime.lobby.friend_teams(&activity, &friends))
            }
            Battle {
                uid,
                activity,
                scene,
            } => {
                let lobby = self.lobby();
                if lobby.fenced {
                    return Err(io::Error::other("Multiplay authority is fenced"));
                }
                let battle = if activity == ID {
                    lobby
                        .runtime
                        .battles
                        .get(&scene)
                        .and_then(|b| b.start_for(&uid))
                } else {
                    None
                };
                serde_json::to_value(battle).map_err(io::Error::other)
            }
            request => self.mutate(None, |lobby| {
                let runtime = &mut lobby.runtime.lobby;
                let result = match request {
                    Create {
                        uid,
                        activity,
                        address,
                        profile,
                        stage,
                        position,
                        public,
                    } => {
                        runtime.create(&uid, &activity, address, profile, &stage, position, public)
                    }
                    Join {
                        uid,
                        activity,
                        team,
                        profile,
                        eligible,
                    } => runtime.join(&uid, &activity, &team, profile, &eligible),
                    Queue {
                        uid,
                        activity,
                        address,
                        profile,
                        pairs,
                    } => runtime.queue(&uid, &activity, address, profile, &pairs),
                    Query {
                        uid,
                        activity,
                        leave,
                    } => runtime.query(&uid, &activity, leave),
                    _ => unreachable!("read and delivery calls are dispatched separately"),
                };
                lobby.project_membership();
                result
            }),
        }
    }
    fn connect(
        &self,
        binding: &Binding<'_>,
        target: &str,
        token: &str,
        seat: Seat,
        now: i64,
    ) -> Option<String> {
        self.mutate(None, |lobby| {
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
            let Lobby {
                runtime:
                    Service {
                        lobby: runtime,
                        battles,
                    },
                rooms,
                ..
            } = lobby;
            let state = runtime.rooms_mut().get_mut(&id)?;
            rooms
                .get_mut(&id)?
                .connect(
                    state,
                    battles,
                    &binding.uid,
                    token,
                    binding.battle,
                    seat,
                    now,
                )
                .ok()?;
            Some(id)
        })
        .ok()
        .flatten()
    }

    fn disconnect(&self, binding: &Binding<'_>) {
        let _ = self.mutate(None, |lobby| {
            let Lobby {
                runtime:
                    Service {
                        lobby: runtime,
                        battles,
                    },
                rooms,
                ..
            } = lobby;
            if let (Some(state), Some(room)) = (
                runtime.rooms_mut().get_mut(&binding.room),
                rooms.get_mut(&binding.room),
            ) {
                room.disconnect(state, battles, &binding.uid, binding.id, binding.battle);
                let _ = room.flush(state, battles, None);
            }
        });
    }

    fn message(&self, binding: &Binding<'_>, message: Message, now: i64) -> io::Result<()> {
        self.mutate(None, |lobby| {
            let Lobby {
                runtime:
                    Service {
                        lobby: runtime,
                        battles,
                    },
                rooms,
                ..
            } = lobby;
            let state = runtime
                .rooms_mut()
                .get_mut(&binding.room)
                .ok_or_else(wire::invalid)?;
            rooms
                .get_mut(&binding.room)
                .ok_or_else(wire::invalid)?
                .message(
                    state,
                    battles,
                    &binding.uid,
                    binding.id,
                    binding.battle,
                    message,
                    now,
                )
        })?
    }

    fn tick(&self, now: i64, limit: usize) -> Vec<Work> {
        self.mutate(None, |lobby| {
            {
                let Lobby {
                    runtime:
                        Service {
                            lobby: runtime,
                            battles,
                        },
                    rooms,
                    ..
                } = lobby;
                runtime.expire_queue();
                for (id, state) in runtime.rooms_mut() {
                    rooms
                        .entry(id.clone())
                        .or_default()
                        .tick(state, battles, now)
                }
            }
            lobby.prune(now);
            match lobby.runtime.battles.work(now, limit) {
                Ok(work) => work,
                Err(error) => {
                    tracing::error!(%error, "Multiplay settlement preparation failed");
                    Vec::new()
                }
            }
        })
        .unwrap_or_default()
    }

    fn prepared(&self, preparation: &Preparation, success: bool) {
        self.lobby().runtime.battles.prepared(preparation, success);
    }

    fn delivered(&self, delivery: &Delivery, success: bool) -> io::Result<()> {
        self.mutate_when(
            |lobby| {
                let Lobby { runtime, rooms, .. } = lobby;
                let applied = runtime.battles.delivered(delivery, success);
                if applied {
                    if let Some(battle) = runtime
                        .battles
                        .get(&delivery.scene)
                        .filter(|battle| battle.all_stored())
                    {
                        for scene in rooms
                            .values()
                            .filter_map(|room| room.scene.as_ref())
                            .filter(|scene| scene.id == delivery.scene)
                        {
                            scene.notify_end(battle);
                        }
                    }
                }
                applied
            },
            |applied| applied.then_some(delivery),
        )
        .map(|_| ())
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
                for work in state.multiplay().tick(now, commits.available_permits()) {
                    let Ok(permit) = Arc::clone(&commits).try_acquire_owned() else {
                        match &work {
                            Work::Prepare(preparation) => state.multiplay().prepared(preparation, false),
                            Work::Apply(delivery) => { let _ = state.multiplay().delivered(delivery, false); }
                        }
                        continue;
                    };
                    let state = Arc::clone(&state);
                    tasks.spawn(async move {
                        let _permit = permit;
                        match work {
                            Work::Prepare(preparation) => {
                                let pending = preparation.clone();
                                let result = tokio::task::spawn_blocking(move || pending.persist()).await;
                                let success = matches!(result, Ok(Ok(())));
                                if !success { tracing::warn!(scene = %preparation.scene, "Multiplay outcome journal prepare failed; retrying"); }
                                state.multiplay().prepared(&preparation, success);
                            }
                            Work::Apply(delivery) => {
                                let applied = apply_outcome(&state, &delivery.uid, delivery.args.clone(), now).await;
                                if !applied { tracing::warn!(scene = %delivery.scene, "Multiplay player receipt unconfirmed; retaining retryable outcome"); }
                                let gateway = state.clone();
                                let _ = tokio::task::spawn_blocking(move || gateway.multiplay().delivered(&delivery, applied)).await;
                            }
                        }
                    });
                }
            }
            _ = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

async fn apply_outcome(state: &ServerState, uid: &str, args: Value, now: i64) -> bool {
    let request = state
        .handle_for(uid)
        .execute(uid, now, Multiplay {
            action: Action::RecordOutcome,
            args,
        });
    match time::timeout(Duration::from_secs(5), request).await {
        Ok(Ok(Ok(reply))) => dtnext_json::from_slice::<Value>(&reply.bytes)
            .is_ok_and(|value| value["result"].as_i64() == Some(0)),
        _ => false,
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
