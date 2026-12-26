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
    net::{TcpListener, TcpStream},
    sync::broadcast,
    time,
};

use crate::ServerState;

use super::{
    battle_protocol::{self, BattleStep},
    codec::{
        self, message_id as wire, BattleRequest, BattleStepAction, BattleStepOperation,
        ChessPosition, Frame, Heartbeat, JoinRequest,
    },
    native_capture::Capture,
    projection::{self, list, number, string, BattleProjection as View},
    team_protocol::{self as team, connection_state, TeamRequest},
};

mod session;

const LOG_TARGET: &str = module_path!();
const MAX_PAYLOAD: usize = 64 * 1024;
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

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
    let subscriptions = Arc::new(Subscriptions::default());
    crate::multiplay_transport::listen(
        listener,
        "AutoChess",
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

// 队伍和场景使用不同的 serverId。重连时旧连接可能尚未退出。
type Subscriptions = Mutex<BTreeMap<String, SceneSubscribers>>;

struct SceneSubscribers {
    members: BTreeMap<String, usize>,
    notices: broadcast::Sender<PeerSceneNotice>,
}

impl Default for SceneSubscribers {
    fn default() -> Self {
        Self {
            members: BTreeMap::new(),
            notices: broadcast::channel(64).0,
        }
    }
}

#[derive(Clone)]
struct PeerSceneNotice {
    uid: String,
    round: i64,
    frame: Frame,
}

async fn next_solo_edit(receiver: &mut Option<broadcast::Receiver<String>>, uid: &str) {
    while let Some(rx) = receiver.as_mut() {
        match rx.recv().await {
            Ok(player) if player != uid => continue,
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return,
            Err(broadcast::error::RecvError::Closed) => *receiver = None,
        }
    }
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
        if self.team || !self.cooperative || self.legacy_season {
            return None;
        }
        self.subscriptions
            .lock()
            .unwrap()
            .get(self.join.server_id)
            .map(|row| row.notices.subscribe())
    }

    async fn send_golden_chars<W: tokio::io::AsyncWrite + Unpin>(
        &self,
        writer: &mut W,
        updated: &mut Value,
        round: i64,
    ) -> io::Result<()> {
        let events = updated
            .as_object_mut()
            .and_then(|row| row.remove("goldenCharBroadcasts"));
        if self.legacy_season || self.team {
            return Ok(());
        }
        for event in events
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(frame) = golden_char_frame(event)? {
                self.share_scene_notice(round, &frame);
                // Consume real promotions before projecting the new board holdings.
                send(writer, frame).await?;
            }
        }
        Ok(())
    }

    fn share_scene_notice(&self, round: i64, frame: &Frame) {
        if self.team || !self.cooperative || self.legacy_season {
            return;
        }
        if let Some(row) = self.subscriptions.lock().unwrap().get(self.join.server_id) {
            let _ = row.notices.send(PeerSceneNotice {
                uid: self.join.uid.to_owned(),
                round,
                frame: frame.clone(),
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
        let pick = battle_protocol::PreparationPick {
            player_index,
            choice: number(choice, "choice") as i8,
        };
        Frame {
            message_id: wire::BATTLE_SPECIAL_PREPARATION_PICK_DN,
            body: battle_protocol::encode_special_preparation_pick(
                &pick,
                number(special, "finTs"),
                number(special, "currQueueIndex") as i8,
                self.legacy_season,
            ),
        }
    }
}

fn heartbeat_reply(mut frame: Frame) -> io::Result<Frame> {
    Heartbeat::decode(&frame.body)?;
    frame.message_id = wire::HEARTBEAT_DN;
    Ok(frame)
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
                send(writer, heartbeat_reply(frame)?).await?;
                early_heartbeats += 1;
                tracing::debug!("AutoChess replied to pre-join heartbeat");
            }
            message_id => {
                tracing::warn!(
                    message_id,
                    payload_len = frame.body.len(),
                    "AutoChess unexpected pre-join message"
                );
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "AutoChess join required",
                ));
            }
        }
    }
    Ok(None)
}

fn join_response(clock: Clock, accepted: bool) -> io::Result<Frame> {
    let error = if accepted {
        ""
    } else {
        "Invalid or expired AutoChess ticket"
    };
    Ok(Frame {
        message_id: wire::JOIN_DN,
        body: codec::encode_join_response(clock.phase_time_seconds(), i32::from(!accepted), error)?,
    })
}

async fn connection(
    stream: TcpStream,
    clock: Clock,
    state: &ServerState,
    capture: Option<&Arc<Capture>>,
    subscriptions: &Subscriptions,
    loopback: bool,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = stream.into_split();
    let Some(frame) = time::timeout(JOIN_TIMEOUT, read_join(&mut reader, &mut writer))
        .await
        .inspect_err(|_| tracing::warn!("AutoChess join timed out"))?
        .inspect_err(
            |error| tracing::warn!(kind = ?error.kind(), "AutoChess handshake read failed"),
        )?
    else {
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
    let ticket = Ticket {
        clock,
        join,
        team,
        cooperative: room_code || room_scene,
        loopback,
        legacy_season: false,
        chat_revision: 0,
        subscriptions,
        subscribed: false,
    };
    let valid_uid = state.autochess_uid_is_valid(ticket.join.uid);
    // 先订阅再读取入场快照，避免漏掉连接建立期间的存档修改。
    let solo_edits =
        (!ticket.team && !ticket.cooperative).then(|| state.router.subscribe_autochess_edits());
    let joined = if valid_shape && valid_uid {
        match ticket.command(state, "connect", json!({})).await {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), team, room_code, "AutoChess join refused by player shard");
                None
            }
        }
    } else {
        tracing::warn!(
            valid_shape,
            valid_uid,
            team,
            room_code,
            id_len = ticket.join.server_id.len(),
            uid_len = ticket.join.uid.len(),
            "AutoChess join rejected"
        );
        None
    };
    tracing::info!(
        accepted = joined.is_some(),
        team,
        "AutoChess join processed"
    );
    send(&mut writer, join_response(clock, joined.is_some())?).await?;
    let Some(snapshot) = joined else {
        return Ok(());
    };
    let mut session =
        session::Session::enter(&mut writer, state, capture, ticket, snapshot, solo_edits).await?;
    session.run(&mut reader).await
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
    let terminal = i32::try_from(terminal)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "卫戍协议领袖战末帧序号超限"))?;
    for sequence in next_step..=terminal {
        send(writer, boss_step(snapshot, sequence)?).await?;
    }
    Ok(())
}

fn teammate_changed(previous: &Value, current: &Value) -> bool {
    let own = number(current, "seat") as usize;
    let before = previous["seats"].as_array().map_or(&[][..], Vec::as_slice);
    let after = current["seats"].as_array().map_or(&[][..], Vec::as_slice);
    before.len() != after.len()
        || before
            .iter()
            .zip(after)
            .enumerate()
            .any(|(index, (old, new))| index != own && old != new)
}

// 席位状态包不含领袖分组和共享生命，休整期间这两项变化都需要重发场景。
fn scene_changed(previous: &Value, current: &Value) -> bool {
    if ["phase", "round", "sceneLost"]
        .iter()
        .any(|&key| current[key] != previous[key])
    {
        return true;
    }
    matches!(
        string(current, "phase"),
        "preparation" | "specialPreparation"
    ) && !current["bossTeamHp"].is_null()
        && (current["groups"] != previous["groups"]
            || current["bossTeamHp"] != previous["bossTeamHp"])
}

async fn send_update(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    previous: &Value,
    current: &Value,
) -> io::Result<()> {
    // 切换观战席时，两份独立机变队列不能按槽位比较。
    if !ticket.team && previous["observer"] != current["observer"] {
        return send(writer, ticket.project(current, View::Phase)?).await;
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
        for (index, choice) in list(&special["playersQueue"]).enumerate() {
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
                ticket.preparation_pick(special, player_index, choice),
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
            return send(writer, ticket.project(current, View::Phase)?).await;
        }
    }
    if ticket.team || scene_changed(previous, current) {
        send(writer, ticket.project(current, View::Phase)?).await
    } else if ticket.cooperative {
        send(writer, ticket.project(current, View::PlayerStatus)?).await?;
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
            send(writer, ticket.project(current, View::Preparation)?).await?;
        }
        Ok(())
    } else {
        Ok(())
    }
}

fn scene_notice_frame(snapshot: &Value, event: &Value, legacy: bool) -> Option<io::Result<Frame>> {
    if legacy {
        return None;
    }
    let code = i16::try_from(event["code"].as_i64()?)
        .ok()
        .filter(|code| *code > 0)?;
    let seat = u8::try_from(number(snapshot, "seat")).ok()?;
    let ints = match event["kind"].as_str()? {
        "shopLevel" => vec![i32::try_from(event["level"].as_i64()?)
            .ok()
            .filter(|lvl| *lvl > 0)?],
        "bossDamage" => vec![],
        // The native perfect-battle bubble routes by intParams[0], not just uIdx.
        "perfectBattle" => vec![i32::from(seat.checked_add(1)?)],
        _ => return None,
    };
    Some(
        battle_protocol::encode_table_scene_notice(seat, code, &ints).map(|body| Frame {
            message_id: wire::BATTLE_SCENE_BROADCAST_DN,
            body,
        }),
    )
}

fn golden_char_frame(event: &Value) -> io::Result<Option<Frame>> {
    let Some(code) = event["code"]
        .as_i64()
        .and_then(|code| i16::try_from(code).ok())
        .filter(|&code| code > 0)
    else {
        return Ok(None);
    };
    let Some(chess_identifier) = event["chessIdentifier"]
        .as_i64()
        .and_then(|id| i32::try_from(id).ok())
        .filter(|&id| id >= 0)
    else {
        return Ok(None);
    };
    let Some(positions) = event["positions"]
        .as_array()
        .and_then(|positions| {
            positions
                .iter()
                .map(|position| i32::try_from(position.as_i64()?).ok())
                .collect::<Option<Vec<_>>>()
        })
        .filter(|positions| positions.len() >= 2)
    else {
        return Ok(None);
    };
    let Some(seat) = event["seat"]
        .as_u64()
        .and_then(|value| u8::try_from(value).ok())
    else {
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
    if ticket.team
        || !ticket.cooperative
        || ticket.legacy_season
        || current["phase"] != "preparation"
    {
        return Ok(());
    }
    let seat = number(current, "seat");
    for gift in list(&current["beaconGifts"]) {
        if gift["recipient"].as_i64() != Some(seat) {
            continue;
        }
        let Some(key) = gift_key(gift) else { continue };
        let Ok(code) = i16::try_from(number(gift, "code")) else {
            continue;
        };
        if code <= 0 || !seen.insert(key) {
            continue;
        }
        send(
            writer,
            Frame {
                message_id: wire::BATTLE_SCENE_BROADCAST_DN,
                body: battle_protocol::encode_beacon_gift(
                    seat as u8,
                    code,
                    string(gift, "chessId"),
                    key.0,
                )?,
            },
        )
        .await?;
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
    let frame = Frame {
        message_id: if ticket.team {
            team::message_id::CHAT_DN
        } else {
            wire::BATTLE_CHAT_DN
        },
        body: codec::encode_chat(uid, emoji_group, emoji_id)?,
    };
    send(writer, frame).await
}

fn actions_at(snapshot: &Value, sequence: i32) -> io::Result<Vec<BattleStepAction>> {
    list(&snapshot["boss"]["history"][sequence.to_string()])
        .map(|action| {
            Ok(BattleStepAction {
                operation: BattleStepOperation::try_from(number(action, "operation") as u8)?,
                params: list(&action["params"])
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

fn departure(view: &Value) -> Frame {
    team::departure(
        view["kickReason"]
            .as_i64()
            .and_then(|value| i8::try_from(value).ok()),
    )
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
        TeamRequest::ChangeBondGroup { option_id } => {
            ("changeBondGroup", json!({"optionId":option_id}))
        }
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
        || old
            .into_iter()
            .flat_map(|rows| rows.keys())
            .any(|id| !new.is_some_and(|rows| rows.contains_key(id)))
}

fn battle_command(request: BattleRequest<'_>, legacy_season: bool) -> (&'static str, Value, Reply) {
    match request {
        BattleRequest::LoadingReady { round_enemies } => (
            "loadingReady",
            json!({"roundEnemies": round_enemies}),
            Reply::Phase,
        ),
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
        BattleRequest::Observe { player_index } => (
            "observe",
            json!({"index":battle_protocol::room_seat(player_index, legacy_season)}),
            Reply::Phase,
        ),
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
        } => (
            "addBondLayers",
            json!({"source":source_instance_id,"sequence":request_sequence,"changes":changes}),
            Reply::Silent,
        ),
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
        } => (
            "useMagic",
            json!({"instId":instance_id,"deployCount":deploy_count,"positions":positions}),
            Reply::Preparation,
        ),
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
        } => (
            "bossActions",
            json!({"sequence": sequence, "playerIndex": battle_protocol::room_seat(player_index, legacy_season), "actions": actions}),
            Reply::BossActions,
        ),
        BattleRequest::BossHistory { .. } => unreachable!("history is a socket projection"),
        BattleRequest::Pause => ("pause", json!({}), Reply::Phase),
        BattleRequest::Resume => ("resume", json!({}), Reply::Phase),
        BattleRequest::Quit => ("quit", json!({}), Reply::Phase),
    }
}
