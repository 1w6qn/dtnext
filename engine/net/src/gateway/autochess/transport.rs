mod commands;
mod join;
mod notices;
mod subscriptions;
mod updates;

use commands::{
    battle_command, boss_step, departure, position_adds_full_preparation, Reply, team_command,
};
use join::connection;
use notices::{gift_key, scene_notice_frame, send_beacon_gifts, send_chat};
use subscriptions::{next_peer_notice, next_solo_edit, PeerSceneNotice, Subscriptions};
use updates::{finish_boss_frames, scene_changed, send_history, send_update, teammate_changed};

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use dtnext_config::clock::Clock;
use dtnext_rules::autochess::simulation::BOSS_STEP_MS;
use dtnext_shard::player_ops::autochess::AutoChess;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::broadcast,
    time,
};

use crate::{gateway::listeners::GameListener, ServerState};

use super::{
    protocol::battle::{self, BattleStep},
    codec::{
        self, message_id as wire, BattleRequest, BattleStepAction, BattleStepOperation,
        heartbeat_reply, ChessPosition, Frame, JoinRequest,
    },
    capture::Capture,
    projection::{self, list, number, string, BattleProjection as View},
    protocol::team::{self, connection_state, TeamRequest},
};

mod session;

const LOG_TARGET: &str = "dtnext_net::autochess::transport";
const MAX_PAYLOAD: usize = 64 * 1024;
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

pub(crate) async fn serve(listener: GameListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    let address = listener.address;
    let capture = match Capture::open(address.ip().is_loopback()) {
        Ok(capture) => capture.map(Arc::new),
        Err(error) => {
            tracing::warn!(%error, "AutoChess local round capture disabled");
            None
        }
    };
    let subscriptions = Arc::new(Subscriptions::default());
    listener.run(
        |stream, peer| {
            let state = Arc::clone(&state);
            let subscriptions = Arc::clone(&subscriptions);
            let capture = if peer.ip().is_loopback() {
                capture.clone()
            } else {
                None
            };
            let loopback = address.ip().is_loopback() && peer.ip().is_loopback();
            async move {
                connection(
                    stream,
                    clock,
                    &state,
                    capture.as_ref(),
                    &subscriptions,
                    loopback,
                )
                .await
            }
        },
        std::future::pending(),
    )
    .await
}

async fn send(writer: &mut (impl AsyncWrite + Unpin), frame: Frame) -> io::Result<()> {
    time::timeout(JOIN_TIMEOUT, frame.write_to(writer)).await?
}

struct Ticket<'a> {
    clock: Clock,
    join: JoinRequest<'a>,
    team: bool,
    cooperative: bool,
    loopback: bool,
    legacy_season: bool,
    chat_revision: u64,
    subscriptions: &'a Subscriptions,
    subscribed: bool,
}

impl Ticket<'_> {
    fn boss_active(&self, view: &Value) -> bool {
        !self.team && string(view, "phase") == "battle" && !view["boss"].is_null()
    }

    async fn command(
        &self,
        state: &ServerState,
        command: &str,
        mut args: Value,
    ) -> io::Result<Value> {
        args["serverId"] = json!(self.join.server_id);
        args["serverToken"] = json!(self.join.server_token);
        args["command"] = json!(command);
        if command == "changePosition" {
            args["nativeLocalLayout"] = json!(self.loopback && !self.cooperative);
        }
        if command == "connect" && self.team {
            args["releaseHint"] = json!(state.observed_build(self.join.uid));
        }
        args["businessNow"] = json!(self.clock.server_time_seconds());
        if self.cooperative && self.team && command == "tick" {
            args["teamTick"] = json!(true);
        }
        if self.cooperative && command != "connect" {
            args["chatSince"] = json!(self.chat_revision);
        }
        let deadline = time::Instant::now() + JOIN_TIMEOUT;
        let admission = state.router.handle_for(self.join.uid).enqueue_operation(
            self.join.uid,
            self.clock.phase_time_seconds(),
            AutoChess {
                action: "socket",
                args,
            },
        );
        let reply = time::timeout_at(deadline, admission)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "AutoChess shard queue timeout"))?
            .map_err(io::Error::other)?;
        let response = time::timeout_at(deadline, reply)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "AutoChess shard reply timeout"))?
            .map_err(|_| io::Error::other("AutoChess player shard closed"))?
            .map_err(|error| {
                let kind = if error.status < 500 {
                    io::ErrorKind::InvalidInput
                } else {
                    io::ErrorKind::Other
                };
                io::Error::new(kind, String::from_utf8_lossy(&error.body).into_owned())
            })?;
        let mut view = dtnext_json::from_slice(&response.bytes).map_err(io::Error::other)?;
        if self.subscribed {
            self.update_connections(&mut view);
        }
        Ok(view)
    }

    async fn send_pending_chats(
        &mut self,
        writer: &mut (impl AsyncWrite + Unpin),
        response: &mut Value,
    ) -> io::Result<()> {
        let Some(Value::Array(chats)) =
            response.as_object_mut().and_then(|row| row.remove("chats"))
        else {
            return Ok(());
        };
        for chat in chats {
            let Some(revision) = chat["revision"]
                .as_u64()
                .filter(|rev| *rev > self.chat_revision)
            else {
                continue;
            };
            send_chat(writer, self, &chat).await?;
            self.chat_revision = revision;
        }
        Ok(())
    }

    fn project(&self, snapshot: &Value, view: View<'_>) -> io::Result<Frame> {
        if self.team {
            projection::team_status(snapshot, self.legacy_season)
        } else {
            projection::battle_status(snapshot, view, self.legacy_season)
        }
    }

    fn preparation_pick(&self, special: &Value, player_index: u8, choice: &Value) -> Frame {
        let pick = battle::PreparationPick {
            player_index,
            choice: number(choice, "choice") as i8,
        };
        Frame {
            message_id: wire::BATTLE_SPECIAL_PREPARATION_PICK_DN,
            body: battle::encode_special_preparation_pick(
                &pick,
                number(special, "finTs"),
                number(special, "currQueueIndex") as i8,
                self.legacy_season,
            ),
        }
    }
}
