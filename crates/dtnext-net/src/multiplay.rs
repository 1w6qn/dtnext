mod checkpoint;
mod room;
mod scene;
mod wire;

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use dtnext_config::clock::Clock;
use dtnext_match::{Delivery, Service, Work};
use dtnext_rules::multiplay::{Action, ID};
use dtnext_shard::player_ops::multiplay::Multiplay;
use rand::{rngs::OsRng, RngCore};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Notify, Semaphore};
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

const MAX_CLIENTS: usize = 512;
// Each live client reserves one slot for disconnect, plus space for normal requests.
const LOBBY_CAPACITY: usize = 2 * MAX_CLIENTS;
type Job = Box<dyn FnOnce(&mut Lobby) + Send>;

#[derive(Default)]
pub struct Gateway {
    address: Option<(u16, Option<String>)>,
    worker: OnceLock<io::Result<mpsc::Sender<Job>>>,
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
    pub fn with_outbox(mut self, path: Option<&Path>) -> anyhow::Result<Self> {
        anyhow::ensure!(
            self.worker.get().is_none(),
            "cannot replace an active Multiplay outbox"
        );
        let mut lobby = Lobby {
            runtime: Service::open(path)?,
            ..Lobby::default()
        };
        checkpoint::restore(&mut lobby)?;
        if self.address.is_some() {
            lobby.runtime.lobby.rebind_addresses(|old| {
                let (host, _) = old.rsplit_once(':')?;
                self.address(host)
            })?;
        }
        self.worker = OnceLock::from(Ok(lobby.start()?));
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

    fn worker(&self) -> io::Result<&mpsc::Sender<Job>> {
        self.worker
            .get_or_init(|| Lobby::default().start())
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), error.to_string()))
    }

    async fn call<R: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Lobby) -> io::Result<R> + Send + 'static,
    ) -> io::Result<R> {
        let permit = self.worker()?.reserve().await.map_err(io::Error::other)?;
        submit(permit, operation).await
    }

    pub(crate) async fn dispatch(&self, request: RoomCommand) -> io::Result<Value> {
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
        let permit = self.worker()?.try_reserve().map_err(io::Error::other)?;
        submit(permit, move |lobby| lobby.dispatch(request)).await
    }
}

async fn submit<R: Send + 'static>(
    permit: mpsc::Permit<'_, Job>,
    operation: impl FnOnce(&mut Lobby) -> io::Result<R> + Send + 'static,
) -> io::Result<R> {
    let (reply, result) = oneshot::channel();
    permit.send(Box::new(move |lobby| {
        let _ = reply.send(operation(lobby));
    }));
    result.await.map_err(io::Error::other)?
}

impl Lobby {
    fn start(mut self) -> io::Result<mpsc::Sender<Job>> {
        let (sender, mut jobs) = mpsc::channel::<Job>(LOBBY_CAPACITY);
        std::thread::Builder::new()
            .name("multiplay-lobby".into())
            .spawn(move || {
                while let Some(job) = jobs.blocking_recv() {
                    job(&mut self);
                    if self.fenced {
                        break;
                    }
                }
            })?;
        Ok(sender)
    }

    fn mutate<R>(&mut self, f: impl FnOnce(&mut Lobby) -> R) -> io::Result<R> {
        self.mutate_when(f, |_| None)
    }

    fn mutate_when<'a, R>(
        &mut self,
        f: impl FnOnce(&mut Lobby) -> R,
        completion: impl FnOnce(&R) -> Option<&'a Delivery>,
    ) -> io::Result<R> {
        let persisted = self.runtime.battles.checkpoint_enabled();
        let deferred = checkpoint::Deferred::begin(persisted);
        let result = f(self);
        if persisted {
            if let Err(error) = checkpoint::save(self, completion(&result)) {
                self.fenced = true;
                tracing::error!(%error, "Multiplay authority fenced after failed checkpoint");
                return Err(error);
            }
        }
        deferred.publish();
        Ok(result)
    }

    fn dispatch(&mut self, request: RoomCommand) -> io::Result<Value> {
        use RoomCommand::*;
        match request {
            Friends { activity, friends } => {
                Ok(self.runtime.lobby.friend_teams(&activity, &friends))
            }
            Battle {
                uid,
                activity,
                scene,
            } => {
                let battle = if activity == ID {
                    self.runtime
                        .battles
                        .get(&scene)
                        .and_then(|b| b.start_for(&uid))
                } else {
                    None
                };
                serde_json::to_value(battle).map_err(io::Error::other)
            }
            request => self.mutate(|lobby| {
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
        &mut self,
        mut session: Session,
        token: &str,
        seat: Seat,
        now: i64,
    ) -> io::Result<Option<Session>> {
        self.mutate(|lobby| {
            if session.battle {
                session.room = lobby
                    .rooms
                    .iter()
                    .find(|(_, room)| {
                        room.scene
                            .as_ref()
                            .is_some_and(|scene| scene.id == session.room)
                    })?
                    .0
                    .clone();
            }
            let Lobby {
                runtime:
                    Service {
                        lobby: runtime,
                        battles,
                    },
                rooms,
                ..
            } = lobby;
            let state = runtime.rooms_mut().get_mut(&session.room)?;
            rooms
                .get_mut(&session.room)?
                .connect(
                    state,
                    battles,
                    &session.uid,
                    token,
                    session.battle,
                    seat,
                    now,
                )
                .ok()?;
            Some(session)
        })
    }

    fn disconnect(&mut self, binding: &Session) {
        let _ = self.mutate(|lobby| {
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

    fn message(&mut self, binding: &Session, message: Message, now: i64) -> io::Result<()> {
        self.mutate(|lobby| {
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

    fn tick(&mut self, now: i64, limit: usize) -> io::Result<Vec<Work>> {
        self.mutate(|lobby| {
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
    }

    fn delivered(&mut self, delivery: &Delivery, success: bool) -> io::Result<()> {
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
    let clients = Arc::new(Semaphore::new(MAX_CLIENTS));
    let mut tasks = tokio::task::JoinSet::new();
    let ticks = run_ticks(&state, clock);
    tokio::pin!(ticks);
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
            result = &mut ticks => return result,
            _ = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

async fn run_ticks(state: &Arc<ServerState>, clock: Clock) -> io::Result<()> {
    const MAX_COMMITS: usize = 32;
    let mut tick = time::interval(Duration::from_millis(50));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut commits = tokio::task::JoinSet::new();
    loop {
        tick.tick().await;
        while commits.try_join_next().is_some() {}
        let limit = MAX_COMMITS.saturating_sub(commits.len());
        let now = clock.server_time_seconds();
        let work = state
            .multiplay()
            .call(move |lobby| lobby.tick(now, limit))
            .await?;
        for item in work {
            let state = Arc::clone(state);
            commits.spawn(async move {
                match item {
                    Work::Prepare(preparation) => {
                        state.multiplay().call(move |lobby| {
                            let success = preparation.persist().is_ok();
                            if !success {
                                tracing::warn!(scene = %preparation.scene, "Multiplay outcome journal prepare failed; retrying");
                            }
                            lobby.runtime.battles.prepared(&preparation, success);
                            Ok(())
                        }).await
                    }
                    Work::Apply(delivery) => {
                        let applied = apply_outcome(&state, &delivery.uid, delivery.args.clone(), now).await;
                        if !applied {
                            tracing::warn!(scene = %delivery.scene, "Multiplay player receipt unconfirmed; retaining retryable outcome");
                        }
                        state.multiplay().call(move |lobby| lobby.delivered(&delivery, applied)).await
                    }
                }
            });
        }
    }
}

async fn apply_outcome(state: &ServerState, uid: &str, args: Value, now: i64) -> bool {
    let request = state.handle_for(uid).execute(
        uid,
        now,
        Multiplay {
            action: Action::RecordOutcome,
            args,
        },
    );
    match time::timeout(Duration::from_secs(5), request).await {
        Ok(Ok(Ok(reply))) => dtnext_json::from_slice::<Value>(&reply.bytes)
            .is_ok_and(|value| value["result"].as_i64() == Some(0)),
        _ => false,
    }
}

struct Session {
    room: String,
    uid: String,
    id: u64,
    battle: bool,
}

struct Binding {
    session: Arc<Session>,
    disconnect: Option<mpsc::OwnedPermit<Job>>,
}

impl Drop for Binding {
    fn drop(&mut self) {
        if let Some(permit) = self.disconnect.take() {
            let session = Arc::clone(&self.session);
            permit.send(Box::new(move |lobby| lobby.disconnect(&session)));
        }
    }
}

async fn connection(socket: TcpStream, gateway: &Gateway, clock: Clock) -> io::Result<()> {
    socket.set_nodelay(true)?;
    let (mut reader, mut writer) = socket.into_split();
    let (send, mut receive) = mpsc::channel::<Frame>(96);
    let close = Arc::new(Notify::new());
    let read = async {
        let mut attached: Option<Binding> = None;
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
                    let session = Arc::clone(&binding.session);
                    gateway
                        .call(move |lobby| lobby.message(&session, message, now))
                        .await?;
                    continue;
                }
            };
            let session = Session {
                room: target,
                uid,
                id: OsRng.next_u64(),
                battle,
            };
            let seat = Seat {
                id: session.id,
                send: send.clone(),
                close: Arc::clone(&close),
            };
            // Construct the guard on the worker so cancellation during connect also queues cleanup.
            let disconnect = gateway
                .worker()?
                .clone()
                .reserve_owned()
                .await
                .map_err(io::Error::other)?;
            let binding = gateway
                .call(move |lobby| {
                    Ok(lobby
                        .connect(session, &token, seat, now)?
                        .map(|session| Binding {
                            session: Arc::new(session),
                            disconnect: Some(disconnect),
                        }))
                })
                .await?;
            if let Some(binding) = binding {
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
