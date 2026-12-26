mod connection;
mod duel_round;
mod exchange;
mod gateway;
pub(crate) mod http;
mod messages;
mod multiplayer;
mod payload;
mod pheromone;
mod pixel;
mod play;
mod scene;
mod wire;

pub(crate) use gateway::Gateway;
pub(crate) use http::{process_invite, refresh_invites, send_invite, BODY_LIMIT};
use payload::{code_body, error_packet, fields, invalid, packet, sequenced, with_sequence, Fields};

use std::io;
use std::sync::Arc;
use std::time::Duration;

use dtnext_config::clock::Clock;
use dtnext_shard::player_ops::arkhub::ArkhubCommand;
use dtnext_shard::ShardResult;
use serde_json::Value;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::{user_accounts::GameSession, ServerState};

const IO_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 512;

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    tracing::info!(address = %listener.local_addr()?, "ArkHub TCP listener ready");
    let context = Arc::new(Context { state, clock });
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = crate::accept(&listener) => {
                let (stream, peer) = accepted?;
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else { continue };
                let context = Arc::clone(&context);
                connections.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection::run(stream, &context).await {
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

impl Context {
    fn now_millis(&self) -> u64 {
        self.clock.server_time_seconds().max(0).saturating_mul(1000) as u64
    }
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
        self.source_session
            .as_ref()
            .is_none_or(|source| source.active())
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
    let shard = state.router.handle_for(uid);
    send(shard, uid, now, command).await
}

async fn send(
    shard: &dtnext_shard::ShardHandle,
    uid: &str,
    now: i64,
    command: ArkhubCommand,
) -> Option<ShardResult> {
    let request = shard.execute(uid, now, command);
    tokio::time::timeout(IO_TIMEOUT, request).await.ok()?.ok()
}
