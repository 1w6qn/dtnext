use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use dtnext_config::clock::Clock;
use dtnext_shard::player_ops::autochess::AutoChess;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::{Semaphore, broadcast},
    task::JoinSet,
    time,
};

use crate::ServerState;

use super::{
    battle_protocol::{self, BattleStep, PreparationStatus, PurchaseResult},
    codec::{
        self, message_id as wire, BattleRequest, BattleStepAction, BattleStepOperation,
        ChessPosition, Frame, Heartbeat, JoinRequest,
    },
    native_capture::Capture,
    projection::{self, number, string, BattleProjection},
    team_protocol::{connection_state, TeamNotification, TeamRequest},
};

const MAX_CONNECTIONS: usize = 512;
const MAX_PAYLOAD: usize = 64 * 1024;
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const BOSS_STEP_MS: u64 = 100;

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    let address = listener.local_addr()?;
    let capture = match Capture::open(address.ip().is_loopback()) {
        Ok(capture) => capture.map(Arc::new),
        Err(error) => {
            tracing::warn!(%error, "AutoChess local round capture disabled");
            None
        }
    };
    tracing::info!(%address, "AutoChess TCP listener ready");
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let subscriptions = Arc::new(Subscriptions::default());
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = accepted?;
                let Ok(permit) = permits.clone().try_acquire_owned() else { continue; };
                let state = state.clone();
                let subscriptions = subscriptions.clone();
                let capture = if peer.ip().is_loopback() { capture.clone() } else { None };
                let loopback = address.ip().is_loopback() && peer.ip().is_loopback();
                connections.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection(stream, clock, &state, capture.as_ref(), &subscriptions, loopback).await {
                        tracing::debug!(%peer, %error, "AutoChess connection closed");
                    }
                });
            }
            _ = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

async fn send(writer: &mut (impl AsyncWrite + Unpin), frame: Frame) -> io::Result<()> {
    time::timeout(
        JOIN_TIMEOUT,
        codec::write_frame(writer, frame.message_id, &frame.body),
    )
    .await?
}

// 队伍和场景使用不同的 serverId。重连时旧连接可能尚未退出。
type Subscriptions = Mutex<BTreeMap<String, SceneSubscribers>>;

struct SceneSubscribers {
    members: BTreeMap<String, usize>,
    notices: broadcast::Sender<PeerSceneNotice>,
}

impl Default for SceneSubscribers {
    fn default() -> Self {
        Self { members: BTreeMap::new(), notices: broadcast::channel(64).0 }
    }
}

#[derive(Clone)]
struct PeerSceneNotice {
    uid: String,
    round: i64,
    frame: Frame,
}

async fn next_peer_notice(
    receiver: &mut Option<broadcast::Receiver<PeerSceneNotice>>,
) -> Option<PeerSceneNotice> {
    loop {
        match receiver.as_mut()?.recv().await {
            Ok(notice) => return Some(notice),
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => {
                *receiver = None;
                return None;
            }
        }
    }
}

struct Ticket<'a> {
    business_clock: Clock,
    join: JoinRequest<'a>,
    team: bool,
    cooperative: bool,
    loopback: bool,
    legacy_season: bool,
    chat_revision: u64,
    subscriptions: &'a Subscriptions,
    subscribed: bool,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if !self.subscribed {
            return;
        }
        let mut rooms = self.subscriptions.lock().unwrap();
        if let Some(members) = rooms.get_mut(self.join.server_id) {
            if let Some(count) = members.members.get_mut(self.join.uid) {
                *count -= 1;
                if *count == 0 {
                    members.members.remove(self.join.uid);
                }
            }
            if members.members.is_empty() {
                rooms.remove(self.join.server_id);
            }
        }
    }
}

impl Ticket<'_> {
    fn subscribe(&mut self) {
        if self.cooperative {
            let mut rooms = self.subscriptions.lock().unwrap();
            let members = rooms.entry(self.join.server_id.to_owned()).or_default();
            *members.members.entry(self.join.uid.to_owned()).or_default() += 1;
            self.subscribed = true;
        }
    }

    fn notice_receiver(&self) -> Option<broadcast::Receiver<PeerSceneNotice>> {
        if self.team || !self.cooperative || self.legacy_season { return None; }
        self.subscriptions.lock().unwrap().get(self.join.server_id)
            .map(|row| row.notices.subscribe())
    }

    fn share_scene_notice(&self, round: i64, frame: &Frame) {
        if self.team || !self.cooperative || self.legacy_season { return; }
        if let Some(row) = self.subscriptions.lock().unwrap().get(self.join.server_id) {
            let _ = row.notices.send(PeerSceneNotice {
                uid: self.join.uid.to_owned(), round, frame: frame.clone(),
            });
        }
    }

    fn update_connections(&self, view: &mut Value) -> bool {
        let Some(seats) = view.get_mut("seats").and_then(Value::as_array_mut) else {
            return false;
        };
        let rooms = self.subscriptions.lock().unwrap();
        let Some(members) = rooms.get(self.join.server_id) else {
            return false;
        };
        let mut changed = false;
        for seat in seats {
            let state = if members.members.contains_key(string(seat, "uid")) {
                connection_state::ONLINE
            } else {
                connection_state::OFFLINE
            };
            if seat["connectionState"].as_i64() != Some(i64::from(state)) {
                seat["connectionState"] = json!(state);
                changed = true;
            }
        }
        changed
    }

    fn boss_active(&self, view: &Value) -> bool {
        !self.team && string(view, "phase") == "battle" && !view["boss"].is_null()
    }

    async fn command(
        &self,
        state: &ServerState,
        clock: Clock,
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
        args["businessNow"] = json!(self.business_clock.server_time_seconds());
        if self.cooperative && self.team && command == "tick" {
            args["teamTick"] = json!(true);
        }
        if self.cooperative && command != "connect" {
            args["chatSince"] = json!(self.chat_revision);
        }
        let deadline = time::Instant::now() + JOIN_TIMEOUT;
        let admission = state
            .handle_for(self.join.uid)
            .enqueue_operation(self.join.uid, clock.server_time_seconds(), AutoChess {
                action: "socket",
                args,
            });
        let reply = time::timeout_at(deadline, admission).await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "AutoChess shard queue timeout"))?
            .map_err(io::Error::other)?;
        let response = time::timeout_at(deadline, reply).await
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
        let Some(Value::Array(chats)) = response.as_object_mut().and_then(|row| row.remove("chats")) else {
            return Ok(());
        };
        for chat in chats {
            let Some(revision) = chat["revision"].as_u64().filter(|rev| *rev > self.chat_revision) else {
                continue;
            };
            send_chat(writer, self, &chat).await?;
            self.chat_revision = revision;
        }
        Ok(())
    }

    fn project(&self, snapshot: &Value, initial: bool) -> io::Result<Frame> {
        if self.team {
            projection::team_status(snapshot, self.legacy_season)
        } else {
            projection::battle_status(
                snapshot,
                if initial {
                    BattleProjection::Initial
                } else {
                    BattleProjection::Phase
                },
                self.legacy_season,
            )
        }
    }
}

// The native transport can send its initial heartbeat before dispatching
// the room join on the next Unity update. It remains unauthenticated until
// a valid JOIN_UP is processed; no room command can run here.
async fn read_join(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
) -> io::Result<Option<Frame>> {
    let mut early_heartbeats = 0;
    while let Some(frame) = codec::read_frame(reader, MAX_PAYLOAD).await? {
        match frame.message_id {
            wire::JOIN_UP => return Ok(Some(frame)),
            wire::HEARTBEAT_UP if early_heartbeats < 2 => {
                let heartbeat = Heartbeat::decode(&frame.body)?;
                send(writer, Frame {
                    message_id: wire::HEARTBEAT_DN,
                    body: heartbeat.encode(),
                }).await?;
                early_heartbeats += 1;
                tracing::debug!("AutoChess replied to pre-join heartbeat");
            }
            message_id => {
                tracing::warn!(message_id, payload_len = frame.body.len(), "AutoChess unexpected pre-join message");
                return Err(io::Error::new(io::ErrorKind::InvalidData, "AutoChess join required"));
            }
        }
    }
    Ok(None)
}

async fn connection(
    stream: TcpStream, clock: Clock, state: &ServerState, capture: Option<&Arc<Capture>>,
    subscriptions: &Subscriptions, loopback: bool,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = stream.into_split();
    let Some(frame) = time::timeout(
        JOIN_TIMEOUT,
        read_join(&mut reader, &mut writer),
    ).await.inspect_err(|_| tracing::warn!("AutoChess join timed out"))?
        .inspect_err(|error| tracing::warn!(kind = ?error.kind(), "AutoChess handshake read failed"))? else {
        tracing::info!("AutoChess client disconnected before join");
        return Ok(());
    };
    let join = JoinRequest::decode(&frame.body).inspect_err(|_| {
        tracing::warn!(payload_len = frame.body.len(), "AutoChess malformed join");
    })?;
    let room_code = (join.server_id.len() == 6
        && join.server_id.bytes().all(|byte| byte.is_ascii_digit()))
        || dtnext_rules::autochess::data::is_legacy_team_id(&join.server_id);
    let room_scene = join.server_id.starts_with("ac-room-");
    let team = room_code || join.server_id.starts_with("ac-team-");
    let valid_shape = (team || room_scene || join.server_id.starts_with("ac-scene-"))
        && join.server_id.len() <= 25
        && join.server_token.len() == 32
        && join
            .server_token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit());
    let mut ticket = Ticket {
        business_clock: clock,
        join,
        team,
        cooperative: room_code || room_scene,
        loopback,
        legacy_season: false,
        chat_revision: 0,
        subscriptions,
        subscribed: false,
    };
    let clock = clock.for_realtime_phases();
    let valid_uid = state.autochess_uid_is_valid(ticket.join.uid);
    let joined = if valid_shape && valid_uid {
        match ticket.command(state, clock, "connect", json!({})).await {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), team, room_code, "AutoChess join refused by player shard");
                None
            }
        }
    } else {
        tracing::warn!(valid_shape, valid_uid, team, room_code, id_len = ticket.join.server_id.len(),
            uid_len = ticket.join.uid.len(), "AutoChess join rejected");
        None
    };
    tracing::info!(accepted = joined.is_some(), team, "AutoChess join processed");
    let error = if joined.is_some() {
        ""
    } else {
        "Invalid or expired AutoChess ticket"
    };
    send(
        &mut writer,
        Frame {
            message_id: wire::JOIN_DN,
            body: codec::encode_join_response(
                clock.server_time_seconds(),
                i32::from(joined.is_none()),
                error,
            )?,
        },
    )
    .await?;
    let Some(mut snapshot) = joined else {
        return Ok(());
    };
    ticket.subscribe();
    if ticket.subscribed {
        ticket.update_connections(&mut snapshot);
    }
    ticket.legacy_season = snapshot["legacySeason"] == true;
    if !ticket.cooperative && !ticket.team && !ticket.legacy_season {
        tracing::info!(phase = string(&snapshot, "phase"), round = number(&snapshot, "round"),
            branch = "initial_projection", "Stronghold solo scene entered");
    }
    ticket.chat_revision = snapshot["revision"].as_u64().unwrap_or_default();
    let initial = ticket.project(&snapshot, true).inspect_err(|error| {
        tracing::warn!(team, kind = ?error.kind(), "AutoChess initial projection failed");
    })?;
    send(&mut writer, initial).await?;
    // A fresh/rejoined scene already receives current holdings via the
    // full-state packet. Only events after that baseline need a toast.
    let mut seen_gifts: BTreeSet<_> = snapshot["beaconGifts"].as_array()
        .into_iter().flatten().filter_map(gift_key).collect();

    let mut peer_notices = ticket.notice_receiver();
    let mut ticks = time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut boss_tick = time::interval(Duration::from_millis(BOSS_STEP_MS));
    boss_tick.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let mut next_step = 0;
    // 仅接入快照携带追帧目标，首个步进前的表情或观战响应可能替换快照。
    let mut catch_up = snapshot["boss"]["elapsedStep"].as_i64()
        .and_then(|step| i32::try_from(step).ok())
        .map(|step| (number(&snapshot, "round"), step));
    loop {
        let frame = {
            let read = time::timeout(IDLE_TIMEOUT, codec::read_frame(&mut reader, MAX_PAYLOAD));
            tokio::pin!(read);
            loop {
                tokio::select! {
                    result = &mut read => break result??,
                    notice = next_peer_notice(&mut peer_notices), if peer_notices.is_some() => {
                        if let Some(notice) = notice.filter(|notice| {
                            notice.uid != ticket.join.uid && notice.round == number(&snapshot, "round")
                        }) {
                            send(&mut writer, notice.frame).await?;
                        }
                    }
                    _ = boss_tick.tick(), if ticket.boss_active(&snapshot) => {
                        let frame_round = number(&snapshot, "round");
                        if ticket.cooperative {
                            let target = catch_up.take()
                                .filter(|(round, _)| *round == frame_round)
                                .map_or(next_step, |(_, step)| step.max(next_step));
                            let mut updated = ticket.command(state, clock, "tick", json!({
                                "observer":snapshot["observer"], "frameSequence":target, "frameRound":frame_round,
                                "catchUp":target > next_step,
                            })).await?;
                            ticket.send_pending_chats(&mut writer, &mut updated).await?;
                            if updated["bossFrame"] == true {
                                let actions = &updated["actions"];
                                if actions.as_array().is_some_and(|actions| !actions.is_empty()) {
                                    snapshot["boss"]["history"][next_step.to_string()] = actions.clone();
                                }
                                snapshot["boss"]["lastSavedStep"] = updated["lastSavedStep"].clone();
                                let mut changed = ticket.update_connections(&mut snapshot);
                                for (i, player) in updated["players"].as_array().into_iter().flatten().enumerate() {
                                    for field in ["bossDamage", "finished"] {
                                        if snapshot["seats"][i][field] != player[field] {
                                            snapshot["seats"][i][field] = player[field].clone();
                                            changed = true;
                                        }
                                    }
                                }
                                if changed {
                                    send(&mut writer, projection::battle_status(
                                        &snapshot, BattleProjection::PlayerStatus, ticket.legacy_season,
                                    )?).await?;
                                }
                            } else {
                                if ticket.boss_active(&updated) && updated["round"] == snapshot["round"] {
                                    send_update(&mut writer, &ticket, &snapshot, &updated).await?;
                                    // 仅补到本次已发布帧之前。动作历史可能含下一帧的排队操作。
                                    if target > next_step {
                                        send_history(&mut writer, &updated, next_step, target).await?;
                                        next_step = target;
                                    }
                                }
                                snapshot = updated;
                            }
                        } else {
                            let reduce_time = number(&snapshot["current"], "bossReduceSeconds");
                            let elapsed_ms = i64::from(next_step) * BOSS_STEP_MS as i64;
                            if reduce_time > 0 && elapsed_ms >= reduce_time * 1000 && elapsed_ms % 1000 == 0
                                && i64::from(next_step) >= number(&snapshot["boss"], "lastSavedStep")
                            {
                                snapshot = ticket.command(state, clock, "bossAdvance", json!({
                                    "step":next_step, "frameRound":frame_round,
                                })).await?;
                            }
                        }
                        if ticket.boss_active(&snapshot) && number(&snapshot, "round") != frame_round {
                            // 连接可能错过两场领袖战之间的休整，必须先下发新场景再从零步进。
                            send(&mut writer, ticket.project(&snapshot, false)?).await?;
                            send_beacon_gifts(&mut writer, &ticket, &snapshot, &mut seen_gifts).await?;
                            next_step = 0;
                            boss_tick.reset_immediately();
                        } else if ticket.boss_active(&snapshot) {
                            send(&mut writer, boss_step(&snapshot, next_step)?).await?;
                            next_step += 1;
                        } else {
                            finish_boss_frames(&mut writer, &snapshot, next_step).await?;
                            send(&mut writer, ticket.project(&snapshot, false)?).await?;
                            send_beacon_gifts(&mut writer, &ticket, &snapshot, &mut seen_gifts).await?;
                            next_step = 0;
                        }
                    }
                    _ = ticks.tick() => {
                        let end = number(&snapshot, "deadline");
                        if (ticket.cooperative && !ticket.boss_active(&snapshot)) || (end > 0 && snapshot["phase"] != "battle" && clock.server_time_seconds() >= end) {
                            let mut updated = match ticket.command(state, clock, "tick", json!({"observer":snapshot["observer"]})).await {
                                Ok(updated) if updated["left"] != true => updated,
                                Ok(updated) => {
                                    if ticket.team { send(&mut writer, departure(&updated)?).await?; }
                                    return Ok(());
                                }
                                Err(error) => return Err(error),
                            };
                            ticket.send_pending_chats(&mut writer, &mut updated).await?;
                            if !ticket.cooperative || updated["revision"] != snapshot["revision"]
                                || teammate_changed(&snapshot, &updated)
                            {
                                send_update(&mut writer, &ticket, &snapshot, &updated).await?;
                                send_beacon_gifts(&mut writer, &ticket, &updated, &mut seen_gifts).await?;
                            }
                            if !ticket.boss_active(&snapshot) && ticket.boss_active(&updated) {
                                next_step = 0;
                                boss_tick.reset_immediately();
                            }
                            snapshot = updated;
                        }
                    }
                }
            }
        };
        let Some(frame) = frame else {
            return Ok(());
        };
        if frame.message_id == wire::HEARTBEAT_UP {
            let heartbeat = Heartbeat::decode(&frame.body)?;
            send(
                &mut writer,
                Frame {
                    message_id: wire::HEARTBEAT_DN,
                    body: heartbeat.encode(),
                },
            )
            .await?;
            continue;
        }
        if ticket.team {
            let Some(request) = TeamRequest::decode(frame.message_id, &frame.body)? else {
                continue;
            };
            if let TeamRequest::GetNameCard { request_id, uid } = request {
                let member = snapshot["seats"]
                    .as_array()
                    .and_then(|seats| seats.iter().find(|seat| seat["uid"] == uid))
                    .or_else(|| (uid == ticket.join.uid).then_some(&snapshot));
                let card =
                    member.map_or_else(|| "{}".to_owned(), |seat| seat["profile"].to_string());
                let notification = TeamNotification::NameCard {
                    request_id,
                    json: &card,
                };
                send(&mut writer, team_frame(notification)?).await?;
                continue;
            }
            let Some((command, args)) = team_command(request) else {
                continue;
            };
            match ticket.command(state, clock, command, args).await {
                Ok(updated) if updated["left"] == true => {
                    send(&mut writer, departure(&updated)?).await?;
                    return Ok(());
                }
                Ok(mut updated) => {
                    ticket.send_pending_chats(&mut writer, &mut updated).await?;
                    send_update(&mut writer, &ticket, &snapshot, &updated).await?;
                    snapshot = updated;
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    send(&mut writer, ticket.project(&snapshot, false)?).await?;
                }
                Err(error) => return Err(error),
            }
        } else {
            let Some(request) =
                BattleRequest::decode(frame.message_id, &frame.body, ticket.legacy_season)?
            else {
                continue;
            };
            if let BattleRequest::BossHistory { sequence } = request {
                send_history(&mut writer, &snapshot, sequence, next_step).await?;
                continue;
            }
            let (command, mut args, kind) = battle_command(request, ticket.legacy_season);
            if ticket.cooperative {
                args["observer"] = snapshot["observer"].clone();
            }
            if matches!(kind, Reply::BossActions) {
                args["step"] = json!(next_step);
                args["frameRound"] = snapshot["round"].clone();
            }
            let loading_ready = command == "loadingReady";
            let trace_solo_resume = !ticket.cooperative && !ticket.team && !ticket.legacy_season
                && matches!(command, "loadingReady" | "pause" | "resume");
            if loading_ready {
                tracing::debug!(
                    phase = string(&snapshot, "phase"),
                    entries = args["roundEnemies"].as_array().map_or(0, Vec::len),
                    "AutoChess received native loading readiness"
                );
            }
            let capture_report = (command == "selfBattleFinish" && !ticket.cooperative && !ticket.legacy_season)
                .then(|| capture.map(|capture| (capture.clone(), args.clone()))).flatten();
            match ticket.command(state, clock, command, args).await {
                Ok(mut updated) => {
                    ticket.send_pending_chats(&mut writer, &mut updated).await?;
                    if trace_solo_resume {
                        let branch = if updated["phaseExpired"] == true {
                            "phase_expired"
                        } else if command == "pause" && updated["phase"] == "paused" {
                            "close_paused_scene"
                        } else if updated != snapshot {
                            "phase_projection"
                        } else {
                            "unchanged"
                        };
                        tracing::info!(action = command, branch,
                            from_phase = string(&snapshot, "phase"), from_round = number(&snapshot, "round"),
                            to_phase = string(&updated, "phase"), to_round = number(&updated, "round"),
                            "Stronghold solo scene transition");
                    }
                    if let Some((capture, report)) = capture_report {
                        if let Err(error) = capture.record(&snapshot, &updated, &report) {
                            tracing::warn!(%error, "AutoChess local round capture failed");
                        }
                    }
                    if updated["phaseExpired"] == true {
                        updated.as_object_mut().unwrap().remove("phaseExpired");
                        send(&mut writer, ticket.project(&updated, false)?).await?;
                        send_beacon_gifts(&mut writer, &ticket, &updated, &mut seen_gifts).await?;
                        if ticket.boss_active(&updated) {
                            next_step = 0;
                            boss_tick.reset_immediately();
                        }
                        snapshot = updated;
                        continue;
                    }
                    let golden_char = updated.as_object_mut()
                        .and_then(|row| row.remove("goldenCharBroadcast"));
                    let scene_notice = updated.as_object_mut()
                        .and_then(|row| row.remove("sceneNotice"));
                    let scene_notice = scene_notice.as_ref()
                        .and_then(|value| scene_notice_frame(&updated, value, ticket.legacy_season))
                        .transpose()?;
                    let late_notice = command == "shopUpgrade";
                    let mut scene_notice = scene_notice;
                    if let Some(frame) = scene_notice.take_if(|_| !late_notice) {
                        ticket.share_scene_notice(number(&snapshot, "round"), &frame);
                        send(&mut writer, frame).await?;
                    }
                    let changed = updated != snapshot;
                    let was_boss = ticket.boss_active(&snapshot);
                    let old = std::mem::replace(&mut snapshot, updated);
                    // 其他席位可能已结束领袖战，表情或观战响应也会先于定时步进带回新场景。
                    let boss_ended = was_boss && !ticket.boss_active(&snapshot);
                    if boss_ended && (ticket.cooperative || matches!(kind, Reply::BossActions)) {
                        finish_boss_frames(&mut writer, &snapshot, next_step).await?;
                        next_step = 0;
                        send_update(&mut writer, &ticket, &old, &snapshot).await?;
                        if matches!(kind, Reply::Phase | Reply::BossActions | Reply::Silent) {
                            send_beacon_gifts(&mut writer, &ticket, &snapshot, &mut seen_gifts).await?;
                            continue;
                        }
                    }
                    if ticket.boss_active(&snapshot) && (!was_boss || old["round"] != snapshot["round"]) {
                        next_step = 0;
                        boss_tick.reset_immediately();
                        if was_boss {
                            send_update(&mut writer, &ticket, &old, &snapshot).await?;
                            send_beacon_gifts(&mut writer, &ticket, &snapshot, &mut seen_gifts).await?;
                            continue;
                        }
                    }
                    if let Some(frame) = purchase_golden_char_frame(
                        &snapshot, golden_char.as_ref(), &kind, ticket.legacy_season,
                    )? {
                        // Play the merge before any board update consumes the old pieces.
                        send(&mut writer, frame).await?;
                    }
                    if ticket.cooperative && !boss_ended && !matches!(kind, Reply::Phase)
                        && (old["observer"] != snapshot["observer"]
                            || old["phase"] != snapshot["phase"]
                            || old["round"] != snapshot["round"]
                            || old["sceneLost"] != snapshot["sceneLost"]
                            || old["specialPreparation"] != snapshot["specialPreparation"]
                            || boss_preparation_changed(&old, &snapshot)
                            || teammate_changed(&old, &snapshot))
                    {
                        send_update(&mut writer, &ticket, &old, &snapshot).await?;
                    }
                    if command == "specialPreparationPick" && !ticket.cooperative {
                        let special = &snapshot["specialPreparation"];
                        let player_index = number(&snapshot, "seat") as u8;
                        let choice = number(&special["playersQueue"][0], "choice") as i8;
                        send(
                            &mut writer,
                            Frame {
                                message_id: wire::BATTLE_SPECIAL_PREPARATION_PICK_DN,
                                body: battle_protocol::encode_special_preparation_pick(
                                    &battle_protocol::PreparationPick {
                                        player_index,
                                        choice,
                                    },
                                    number(special, "finTs"),
                                    number(special, "currQueueIndex") as i8,
                                    ticket.legacy_season,
                                ),
                            },
                        )
                        .await?;
                    }
                    let frame = match kind {
                        Reply::Phase
                            if changed
                                && ticket.cooperative
                                && command != "observe"
                                && command != "cancelObserve" =>
                        {
                            send_update(&mut writer, &ticket, &old, &snapshot).await?;
                            None
                        }
                        Reply::Phase
                            if command == "pause"
                                && !ticket.cooperative
                                && !ticket.legacy_season
                                && snapshot["phase"] == "paused" =>
                        {
                            // 暂离后由新连接恢复。旧场景的迟到放弃请求不能结算保留中的对局。
                            return send(&mut writer, Frame {
                                message_id: wire::BATTLE_PLAYER_KICK_DN,
                                body: vec![battle_protocol::SCENE_END_QUIT],
                            }).await;
                        }
                        // 已生效的单人续局可重传。回实际整备，哪怕此连接已缓存同一视图。
                        Reply::Phase if command == "resume" && !ticket.cooperative && !ticket.legacy_season
                            && matches!(string(&snapshot, "phase"), "preparation" | "specialPreparation") =>
                        {
                            Some(ticket.project(&snapshot, false)?)
                        }
                        // 终局重传没有状态差异，仍需补发结算视图。
                        Reply::Phase if changed || (snapshot["phase"] == "finished"
                            && matches!(command, "selfBattleFinish" | "helpBattleFinish" | "quit")) =>
                        {
                            Some(ticket.project(&snapshot, false)?)
                        }
                        Reply::Phase => None,
                        Reply::BossActions | Reply::Silent => None,
                        Reply::Preparation if command == "selfChoicePick" => Some(
                            projection::battle_status(&snapshot, BattleProjection::OwnPreparation, ticket.legacy_season)?,
                        ),
                        Reply::Preparation if command == "shopRefresh" && !ticket.legacy_season => {
                            send(
                                &mut writer,
                                projection::battle_status(&snapshot, BattleProjection::Preparation, false)?,
                            ).await?;
                            Some(projection::battle_status(&snapshot, BattleProjection::Frozen(false), false)?)
                        }
                        Reply::Preparation => Some(projection::battle_status(
                            &snapshot,
                            BattleProjection::Preparation,
                            ticket.legacy_season,
                        )?),
                        Reply::Position(reserve_tokens) => {
                            let before = &old["economy"];
                            let after = &snapshot["economy"];
                            if position_adds_full_preparation(
                                before, after, ticket.legacy_season, ticket.cooperative,
                            ) {
                                // Deploying a reserve piece can release a queued reward.
                                // The position reply alone does not describe newly granted pieces.
                                send(
                                    &mut writer,
                                    projection::battle_status(&snapshot, BattleProjection::Preparation, ticket.legacy_season)?,
                                ).await?;
                            }
                            Some(projection::battle_status(
                                &snapshot,
                                BattleProjection::Position(&reserve_tokens),
                                ticket.legacy_season,
                            )?)
                        }
                        Reply::Purchase(id) => {
                            let response = projection::battle_status(
                                &snapshot, BattleProjection::Purchase(id), ticket.legacy_season,
                            )?;

                            Some(response)
                        }
                        Reply::Frozen(frozen) => Some(projection::battle_status(
                            &snapshot,
                            BattleProjection::Frozen(frozen),
                            ticket.legacy_season,
                        )?),
                    };
                    if let Some(frame) = frame {
                        send(&mut writer, frame).await?;
                    }
                    // Shop notifications validate against the new shop level.
                    if let Some(frame) = scene_notice {
                        ticket.share_scene_notice(number(&snapshot, "round"), &frame);
                        send(&mut writer, frame).await?;
                    }
                    if changed {
                        send_beacon_gifts(&mut writer, &ticket, &snapshot, &mut seen_gifts).await?;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    if loading_ready {
                        tracing::warn!(%error, "AutoChess rejected native loading readiness");
                    }
                    if trace_solo_resume {
                        tracing::info!(action = command, branch = "invalid_input",
                            phase = string(&snapshot, "phase"), round = number(&snapshot, "round"),
                            "Stronghold solo scene transition rejected");
                    }
                    if let Reply::Purchase(id) = kind {
                        send(
                            &mut writer,
                            Frame {
                                message_id: wire::BATTLE_SHOP_BUY_DN,
                                body: PreparationStatus::encode_purchase_response(
                                    id,
                                    PurchaseResult::Failed,
                                    None,
                                    ticket.legacy_season,
                                )?,
                            },
                        )
                        .await?;
                    } else if !matches!(kind, Reply::BossActions | Reply::Silent) {
                        send(&mut writer, ticket.project(&snapshot, false)?).await?;
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}

async fn send_history(
    writer: &mut (impl AsyncWrite + Unpin),
    snapshot: &Value,
    sequence: i32,
    end: i32,
) -> io::Result<()> {
    let start = sequence.max(0).min(end);
    for start in (start..end).step_by(128) {
        let end = end.min(start.saturating_add(128));
        let actions: Vec<_> = (start..end)
            .map(|step| actions_at(snapshot, step))
            .collect::<io::Result<_>>()?;
        let steps: Vec<_> = (start..end)
            .zip(&actions)
            .map(|(sequence, actions)| BattleStep {
                sequence,
                duration: BOSS_STEP_MS as i32,
                actions,
            })
            .collect();
        send(
            writer,
            Frame {
                message_id: wire::BATTLE_BOSS_HISTORY_DN,
                body: battle_protocol::encode_battle_history(&steps)?,
            },
        )
        .await?;
    }
    Ok(())
}

async fn finish_boss_frames(
    writer: &mut (impl AsyncWrite + Unpin),
    snapshot: &Value,
    next_step: i32,
) -> io::Result<()> {
    let Some(terminal) = snapshot["boss"]["lastSavedStep"].as_i64() else {
        return Ok(());
    };
    let terminal = i32::try_from(terminal).map_err(|_| io::Error::new(
        io::ErrorKind::InvalidData, "卫戍协议领袖战末帧序号超限",
    ))?;
    for sequence in next_step..=terminal {
        send(writer, boss_step(snapshot, sequence)?).await?;
    }
    Ok(())
}

fn teammate_changed(previous: &Value, current: &Value) -> bool {
    let own = number(current, "seat") as usize;
    let before = previous["seats"].as_array().map_or(&[][..], Vec::as_slice);
    let after = current["seats"].as_array().map_or(&[][..], Vec::as_slice);
    before.len() != after.len() || before.iter().zip(after).enumerate()
        .any(|(index, (old, new))| index != own && old != new)
}

// 席位状态包不含领袖分组和共享生命，休整期间这两项变化都需要重发场景。
fn boss_preparation_changed(previous: &Value, current: &Value) -> bool {
    matches!(string(current, "phase"), "preparation" | "specialPreparation")
        && !current["bossTeamHp"].is_null()
        && (current["groups"] != previous["groups"] || current["bossTeamHp"] != previous["bossTeamHp"])
}

async fn send_update(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    previous: &Value,
    current: &Value,
) -> io::Result<()> {
    // 切换观战席时，两份独立机变队列不能按槽位比较。
    if !ticket.team && previous["observer"] != current["observer"] {
        return send(writer, ticket.project(current, false)?).await;
    }
    if !ticket.team
        && ticket.cooperative
        && previous["phase"] == "specialPreparation"
        && previous["round"] == current["round"]
    {
        let before = &previous["specialPreparation"];
        let special = &current["specialPreparation"];
        let shared = special["isCoopSelection"] == true;
        let mut sent_pick = false;
        for (index, choice) in special["playersQueue"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if number(choice, "choice") < 0 || choice == &before["playersQueue"][index] {
                continue;
            }
            let player_index = if shared {
                number(choice, "uidIndex") as u8
            } else {
                current["observationSeat"]
                    .as_i64()
                    .unwrap_or_else(|| number(current, "seat")) as u8
            };
            send(
                writer,
                Frame {
                    message_id: wire::BATTLE_SPECIAL_PREPARATION_PICK_DN,
                    body: battle_protocol::encode_special_preparation_pick(
                        &battle_protocol::PreparationPick {
                            player_index,
                            choice: number(choice, "choice") as i8,
                        },
                        number(special, "finTs"),
                        number(special, "currQueueIndex") as i8,
                        ticket.legacy_season,
                    ),
                },
            )
            .await?;
            sent_pick = true;
        }
        // 跳过退出席或无可领项的席位时没有选择回执，玩家状态包也不携带机变游标。
        if shared
            && !sent_pick
            && current["phase"] == "specialPreparation"
            && (special["currQueueIndex"] != before["currQueueIndex"]
                || special["finTs"] != before["finTs"])
        {
            return send(writer, ticket.project(current, false)?).await;
        }
    }
    if ticket.team || boss_preparation_changed(previous, current)
        || current["phase"] != previous["phase"] || current["round"] != previous["round"]
        || current["sceneLost"] != previous["sceneLost"]
    {
        send(writer, ticket.project(current, false)?).await
    } else if ticket.cooperative {
        send(
            writer,
            projection::battle_status(
                current,
                BattleProjection::PlayerStatus,
                ticket.legacy_season,
            )?,
        )
        .await?;
        let observed = current["observer"].as_u64().map(|index| index as usize);
        if observed.is_some_and(|index| {
            let player = &current["seats"][index];
            let before = &previous["seats"][index];
            [
                "economy",
                "playerSkill",
                "battleSpecialEffects",
                "skillBondMaxAdd",
                "bounties",
            ]
            .iter()
            .any(|&key| player[key] != before[key])
        }) {
            send(
                writer,
                projection::battle_status(
                    current,
                    BattleProjection::Preparation,
                    ticket.legacy_season,
                )?,
            )
            .await?;
        }
        Ok(())
    } else {
        Ok(())
    }
}

fn scene_notice_frame(snapshot: &Value, event: &Value, legacy: bool) -> Option<io::Result<Frame>> {
    if legacy { return None; }
    let code = i16::try_from(event["code"].as_i64()?).ok().filter(|code| *code > 0)?;
    let seat = u8::try_from(number(snapshot, "seat")).ok()?;
    let ints = match event["kind"].as_str()? {
        "shopLevel" => vec![i32::try_from(event["level"].as_i64()?).ok().filter(|lvl| *lvl > 0)?],
        "bossDamage" => vec![],
        // The native perfect-battle bubble routes by intParams[0], not just uIdx.
        "perfectBattle" => vec![i32::from(seat.checked_add(1)?)],
        _ => return None,
    };
    Some(battle_protocol::encode_table_scene_notice(seat, code, &ints).map(|body| Frame {
        message_id: wire::BATTLE_SCENE_BROADCAST_DN, body,
    }))
}

fn purchase_golden_char_frame(
    snapshot: &Value, event: Option<&Value>, kind: &Reply, legacy_season: bool,
) -> io::Result<Option<Frame>> {
    if legacy_season || !matches!(kind, Reply::Purchase(_)) {
        return Ok(None);
    }
    event.map_or(Ok(None), |event| golden_char_frame(snapshot, event))
}

fn golden_char_frame(snapshot: &Value, event: &Value) -> io::Result<Option<Frame>> {
    let Some(code) = event["code"].as_i64()
        .and_then(|code| i16::try_from(code).ok()).filter(|&code| code > 0) else {
        return Ok(None);
    };
    let Some(chess_identifier) = event["chessIdentifier"].as_i64()
        .and_then(|id| i32::try_from(id).ok()).filter(|&id| id >= 0) else {
        return Ok(None);
    };
    let Some(positions) = event["positions"].as_array().and_then(|positions| {
        positions.iter().map(|position| i32::try_from(position.as_i64()?).ok()).collect::<Option<Vec<_>>>()
    }).filter(|positions| positions.len() >= 2) else {
        return Ok(None);
    };
    let Ok(seat) = u8::try_from(number(snapshot, "seat")) else {
        return Ok(None);
    };
    Ok(Some(Frame {
        message_id: wire::BATTLE_SCENE_BROADCAST_DN,
        body: battle_protocol::encode_golden_char(seat, code, chess_identifier, &positions)?,
    }))
}

fn gift_key(gift: &Value) -> Option<(u8, i32)> {
    Some((
        u8::try_from(gift["sender"].as_u64()?).ok()?,
        i32::try_from(gift["sourceItem"].as_i64()?).ok()?,
    ))
}

async fn send_beacon_gifts(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    current: &Value,
    seen: &mut BTreeSet<(u8, i32)>,
) -> io::Result<()> {
    if ticket.team || !ticket.cooperative || ticket.legacy_season || current["phase"] != "preparation" {
        return Ok(());
    }
    let seat = number(current, "seat");
    for gift in current["beaconGifts"].as_array().into_iter().flatten() {
        if gift["recipient"].as_i64() != Some(seat) {
            continue;
        }
        let Some(key) = gift_key(gift) else { continue };
        let Ok(code) = i16::try_from(number(gift, "code")) else { continue };
        if code <= 0 || !seen.insert(key) {
            continue;
        }
        send(writer, Frame {
            message_id: wire::BATTLE_SCENE_BROADCAST_DN,
            body: battle_protocol::encode_beacon_gift(
                seat as u8, code, string(gift, "chessId"), key.0,
            )?,
        }).await?;
    }
    Ok(())
}

async fn send_chat(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    chat: &Value,
) -> io::Result<()> {
    let uid = string(chat, "uid");
    let emoji_group = string(chat, "group");
    let emoji_id = string(chat, "emoji");
    let frame = if ticket.team {
        team_frame(TeamNotification::Chat {
            uid,
            emoji_group,
            emoji_id,
        })?
    } else {
        Frame {
            message_id: wire::BATTLE_CHAT_DN,
            body: battle_protocol::encode_battle_chat(uid, emoji_group, emoji_id)?,
        }
    };
    send(writer, frame).await
}

fn actions_at(snapshot: &Value, sequence: i32) -> io::Result<Vec<BattleStepAction>> {
    snapshot["boss"]["history"][sequence.to_string()]
        .as_array()
        .into_iter()
        .flatten()
        .map(|action| {
            Ok(BattleStepAction {
                operation: BattleStepOperation::try_from(number(action, "operation") as u8)?,
                params: action["params"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                    .map(|value| value as i32)
                    .collect(),
            })
        })
        .collect()
}

fn boss_step(snapshot: &Value, sequence: i32) -> io::Result<Frame> {
    Ok(Frame {
        message_id: wire::BATTLE_BOSS_STEP_DN,
        body: BattleStep {
            sequence,
            duration: BOSS_STEP_MS as i32,
            actions: &actions_at(snapshot, sequence)?,
        }
        .encode()?,
    })
}

fn departure(view: &Value) -> io::Result<Frame> {
    match view["kickReason"].as_i64().and_then(|value| i8::try_from(value).ok()) {
        Some(reason) => team_frame(TeamNotification::Kick { reason }),
        None => team_frame(TeamNotification::Leave),
    }
}

fn team_frame(notification: TeamNotification<'_>) -> io::Result<Frame> {
    Ok(Frame {
        message_id: notification.message_id(),
        body: notification.encode()?,
    })
}

fn team_command(request: TeamRequest<'_>) -> Option<(&'static str, Value)> {
    Some(match request {
        TeamRequest::Leave => ("leave", json!({})),
        TeamRequest::BackTeam => ("backTeam", json!({})),
        TeamRequest::ReadyInRoom { ready } => ("readyInRoom", json!({"ready":ready})),
        TeamRequest::StartMatch => ("startMatch", json!({})),
        TeamRequest::CancelMatch => ("cancelMatch", json!({})),
        TeamRequest::Kick { uid } => ("kick", json!({"uid":uid})),
        TeamRequest::ChangeMode { mode_id } => ("changeMode", json!({"modeId":mode_id})),
        TeamRequest::ChangeMatchOption { option } => {
            ("changeMatchOption", json!({"option":option}))
        }
        TeamRequest::ChangeMatchFlag { match_flag } => {
            ("changeMatchFlag", json!({"matchFlag":match_flag}))
        }
        TeamRequest::Chat {
            emoji_group,
            emoji_id,
        } => ("chat", json!({"emojiGroup":emoji_group,"emojiId":emoji_id})),
        TeamRequest::EnemyAssignReady { ready } => ("enemyAssignReady", json!({"ready": ready})),
        TeamRequest::ChooseStrategy { skip, strategy } => {
            ("chooseStrategy", json!({"strategy":strategy,"skip":skip}))
        }
        TeamRequest::DiyChooseReady {
            selected_identifiers,
        } => (
            "diyChooseReady",
            json!({"identifiers": selected_identifiers}),
        ),
        TeamRequest::DiyChooseRevoke => ("diyChooseRevoke", json!({})),
        TeamRequest::ChangeBondGroup { option_id } => ("changeBondGroup", json!({"optionId":option_id})),
        TeamRequest::GetNameCard { .. } => return None,
    })
}

enum Reply {
    Phase,
    BossActions,
    Silent,
    Preparation,
    Position(Vec<ChessPosition>),
    Purchase(i32),
    Frozen(bool),
}

// PreparationStatus establishes the full roster and bond list. The 2.8.01
// Regulation client's BoardStatus refresh (RVA 0xBEF750) only updates bond IDs
// already in its list. Use the existing full update when a solo move creates
// or removes a bond row; edits to an existing row still use the position delta.
fn position_adds_full_preparation(
    before: &Value,
    after: &Value,
    legacy_season: bool,
    cooperative: bool,
) -> bool {
    if before["characters"] != after["characters"] || before["equipment"] != after["equipment"] {
        return true;
    }
    if legacy_season || cooperative {
        return false;
    }
    let old = before["bonds"].as_object();
    let new = after["bonds"].as_object();
    old.map_or(0, |rows| rows.len()) != new.map_or(0, |rows| rows.len())
        || old.into_iter().flat_map(|rows| rows.keys())
            .any(|id| !new.is_some_and(|rows| rows.contains_key(id)))
}

fn battle_command(request: BattleRequest<'_>, legacy_season: bool) -> (&'static str, Value, Reply) {
    match request {
        BattleRequest::LoadingReady { round_enemies } => {
            let enemies: Vec<_> = round_enemies.into_iter().map(|enemy| json!({
                "enemyType": enemy.enemy_type, "enemyKey": enemy.enemy_key, "count": enemy.count,
                "actionIndex": enemy.action_index, "round": enemy.round,
            })).collect();
            (
                "loadingReady",
                json!({"roundEnemies": enemies}),
                Reply::Phase,
            )
        }
        BattleRequest::PreparationReady { ready_type } => (
            "preparationReady",
            json!({"readyType": ready_type}),
            Reply::Phase,
        ),
        BattleRequest::SelfBattleFinish {
            round,
            from_rejoin,
            escaped_instance_ids,
            escaped_token_instance_ids,
            killed,
            characters,
            ..
        } => {
            let characters: Vec<_> = characters.into_iter().map(|unit| json!({
                "instanceId":unit.instance_id,"hpRatio":unit.hp_ratio,"spRatio":unit.sp_ratio,"respawnRatio":unit.respawn_ratio,
            })).collect();
            let kills: Vec<_> = killed
                .into_iter()
                .map(|kill| kill.enemy_instance_id)
                .collect();
            (
                "selfBattleFinish",
                json!({"round":round, "fromRejoin":from_rejoin, "escaped":escaped_instance_ids,
                "escapedTokens":escaped_token_instance_ids,"killed":kills,"characters":characters}),
                Reply::Phase,
            )
        }
        BattleRequest::HelpBattleFinish {
            round,
            from_rejoin,
            escaped,
            killed,
        } => {
            let project_enemy = |enemy: codec::HelpBattleEnemy<'_>| {
                json!({
                    "ownerIndex": battle_protocol::room_seat(enemy.owner_index, legacy_season), "enemyId": enemy.enemy_id,
                    "instanceId": enemy.instance_id, "token": enemy.token,
                })
            };
            let escaped: Vec<_> = escaped.into_iter().map(project_enemy).collect();
            let kills: Vec<_> = killed.into_iter().map(|kill| json!({
                "killerIndex": battle_protocol::room_seat(kill.killer_index, legacy_season), "enemy": project_enemy(kill.enemy),
                "attackerInstanceId": kill.attacker_instance_id, "damageSource": kill.damage_source,
            })).collect();
            (
                "helpBattleFinish",
                json!({"round": round, "fromRejoin": from_rejoin, "escaped": escaped, "killed": kills}),
                Reply::Phase,
            )
        }
        BattleRequest::Observe { player_index } => {
            ("observe", json!({"index":battle_protocol::room_seat(player_index, legacy_season)}), Reply::Phase)
        }
        BattleRequest::CancelObserve => ("cancelObserve", json!({}), Reply::Phase),
        BattleRequest::Chat {
            emoji_group,
            emoji_id,
        } => (
            "chat",
            json!({"emojiGroup":emoji_group,"emojiId":emoji_id}),
            Reply::Phase,
        ),
        BattleRequest::AddBondLayers {
            source_instance_id,
            request_sequence,
            changes,
        } => {
            let changes: Vec<_> = changes
                .into_iter()
                .map(|change| {
                    json!({
                        "temporary":change.temporary,"bondIdentifier":change.bond_identifier,
                        "addCount":change.add_count,"totalCount":change.total_count,
                    })
                })
                .collect();
            (
                "addBondLayers",
                json!({"source":source_instance_id,"sequence":request_sequence,"changes":changes}),
                Reply::Silent,
            )
        }
        BattleRequest::UsePlayerSkill {
            target_type,
            params,
        } => (
            "useSkill",
            json!({"targetType":target_type,"params":params}),
            Reply::Preparation,
        ),
        BattleRequest::UseMagic {
            instance_id,
            deploy_count,
            positions,
        } => {
            let positions: Vec<_> = positions
                .into_iter()
                .map(|position| {
                    json!({
                        "instId":position.instance_id,"position":position.position,
                        "direction":position.direction,"chessType":position.chess_type,
                    })
                })
                .collect();
            (
                "useMagic",
                json!({"instId":instance_id,"deployCount":deploy_count,"positions":positions}),
                Reply::Preparation,
            )
        }
        BattleRequest::ShopRefresh => ("shopRefresh", json!({}), Reply::Preparation),
        BattleRequest::ShopBuy {
            request_id,
            slot_id,
            is_special,
        } => (
            "shopBuy",
            json!({
                "requestId": request_id, "slotId": slot_id, "isSpecial": is_special,
            }),
            Reply::Purchase(request_id),
        ),
        BattleRequest::ShopFrozen { is_frozen } => (
            "shopFrozen",
            json!({"isFrozen": is_frozen}),
            Reply::Frozen(is_frozen),
        ),
        BattleRequest::ShopUpgrade => ("shopUpgrade", json!({}), Reply::Preparation),
        BattleRequest::UseEquip {
            char_chess_instance_id,
            equip_chess_instance_id,
            is_change_equip,
            unload_instance_id,
        } => (
            "useEquip",
            json!({
                "charChessInstId": char_chess_instance_id, "equipChessInstId": equip_chess_instance_id,
                "isChangeEquip": is_change_equip, "unloadInstId": unload_instance_id,
            }),
            Reply::Preparation,
        ),
        BattleRequest::DestroyChess {
            instance_id,
            chess_type,
        } => (
            "destroyChess",
            json!({"instId": instance_id, "chessType": chess_type}),
            Reply::Preparation,
        ),
        BattleRequest::ChangePosition {
            deploy_count,
            positions,
        } => {
            let reserve_tokens = positions
                .iter()
                .copied()
                .filter(|position| {
                    !legacy_season && position.chess_type == 3 && position.position <= 0
                })
                .collect();
            let positions: Vec<_> = positions
                .into_iter()
                .map(|position| {
                    json!({
                        "instId": position.instance_id, "position": position.position,
                        "direction": position.direction, "chessType": position.chess_type,
                    })
                })
                .collect();
            (
                "changePosition",
                json!({"deployCount": deploy_count, "positions": positions}),
                Reply::Position(reserve_tokens),
            )
        }
        BattleRequest::SpecialPreparationPick { slot_id } => (
            "specialPreparationPick",
            json!({"slotId": slot_id}),
            Reply::Phase,
        ),
        BattleRequest::SelfChoicePick { slot_id } => (
            "selfChoicePick",
            json!({"slotId": slot_id}),
            Reply::Preparation,
        ),
        BattleRequest::BossActions {
            sequence,
            player_index,
            actions,
        } => {
            let actions: Vec<_> = actions
                .into_iter()
                .map(|action| {
                    json!({
                        "operation": action.operation as u8, "params": action.params,
                    })
                })
                .collect();
            (
                "bossActions",
                json!({"sequence": sequence, "playerIndex": battle_protocol::room_seat(player_index, legacy_season), "actions": actions}),
                Reply::BossActions,
            )
        }
        BattleRequest::BossHistory { .. } => unreachable!("history is a socket projection"),
        BattleRequest::Pause => ("pause", json!({}), Reply::Phase),
        BattleRequest::Resume => ("resume", json!({}), Reply::Phase),
        BattleRequest::Quit => ("quit", json!({}), Reply::Phase),
    }
}

#[cfg(test)]
mod golden_char_purchase_tests {
    use super::*;

    #[test]
    fn native_table_notices_carry_the_expected_payloads() {
        use super::codec::Reader;
        for (event, expected) in [
            (json!({"code": 3, "kind": "shopLevel", "level": 3}), vec![3]),
            (json!({"code": 7, "kind": "bossDamage"}), vec![]),
            (json!({"code": 18, "kind": "perfectBattle"}), vec![2]),
        ] {
            let view = json!({"seat": 1});
            let frame = scene_notice_frame(&view, &event, false).unwrap().unwrap();
            let mut reader = Reader::new(&frame.body);
            assert_eq!(frame.message_id, wire::BATTLE_SCENE_BROADCAST_DN);
            assert_eq!(reader.read_u8().unwrap(), 2);
            assert_eq!(i64::from(reader.read_i16().unwrap()), event["code"].as_i64().unwrap());
            assert!(reader.read_list2(Reader::read_string2).unwrap().is_empty());
            assert_eq!(reader.read_list2(Reader::read_i32).unwrap(), expected);
            assert!(scene_notice_frame(&view, &event, true).is_none());
        }
        assert!(scene_notice_frame(
            &json!({"seat": 1}), &json!({"code": 2, "kind": "shopLevel"}), false,
        ).is_none());
    }

    #[test]
    fn sends_merge_effect_on_buy_for_the_own_seat() {
        let snapshot = json!({"seat": 1, "observer": -1});
        let event = json!({"code": 55, "chessIdentifier": 102, "positions": [1, 2]});
        let frame = purchase_golden_char_frame(&snapshot, Some(&event), &Reply::Purchase(3), false)
            .unwrap().unwrap();
        assert_eq!(frame.message_id, wire::BATTLE_SCENE_BROADCAST_DN);
        assert_eq!(&frame.body[..3], &[2, 0, 55]);
        assert!(purchase_golden_char_frame(&snapshot, None, &Reply::Purchase(3), false)
            .unwrap().is_none());
        assert!(purchase_golden_char_frame(&snapshot, Some(&event), &Reply::Preparation, false)
            .unwrap().is_none());
        assert!(purchase_golden_char_frame(&snapshot, Some(&event), &Reply::Purchase(3), true)
            .unwrap().is_none());
    }
}
