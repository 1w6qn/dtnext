mod connection;
mod duel_round;
mod exchange;
pub(crate) mod http;
mod messages;
mod multiplayer;
mod payload;
mod pheromone;
mod pixel;
mod play;
mod scene;
mod sessions;
mod wire;

pub(crate) use sessions::Gateway;
pub(crate) use http::{process_invite, refresh_invites, send_invite, BODY_LIMIT};
use payload::{code_body, error_packet, fields, invalid, packet, sequenced, with_sequence, Fields};

use std::io;
use std::sync::Arc;
use std::time::Duration;

use dtnext_config::clock::Clock;
use dtnext_shard::player_ops::arkhub::ArkhubCommand;
use dtnext_shard::ShardResult;
use serde_json::Value;

use crate::gateway::listeners::GameListener;
use crate::{accounts::GameSession, ServerState};

const IO_TIMEOUT: Duration = Duration::from_secs(30);
const OK: u64 = 100;

pub(super) async fn serve(listener: GameListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    let context = Arc::new(Context { state, clock });
    listener.run(
        |stream, _| {
            let context = Arc::clone(&context);
            async move { connection::run(stream, &context).await }
        },
        std::future::pending(),
    )
    .await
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
