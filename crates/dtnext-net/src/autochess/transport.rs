use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use dtnext_core::Clock;
use dtnext_shard::ShardRequest;
use serde_json::{json, Value};
use tokio::{
    io::AsyncWrite,
    net::{TcpListener, TcpStream},
    sync::{oneshot, Semaphore},
    task::JoinSet,
    time,
};

use crate::ServerState;

use super::{
    battle_protocol::{self, BattleStep, PreparationStatus, PurchaseResult},
    codec::{
        self, message_id as wire, BattleRequest, BattleStepAction, BattleStepOperation, Frame,
        Heartbeat, JoinRequest,
    },
    projection::{self, number, string, BattleProjection},
    team_protocol::{TeamNotification, TeamRequest},
};

const MAX_CONNECTIONS: usize = 512;
const MAX_PAYLOAD: usize = 64 * 1024;
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const BOSS_STEP_MS: u64 = 100;

pub async fn bind(ip: IpAddr, configured: Option<&str>) -> io::Result<TcpListener> {
    if let Some(address) = configured {
        return TcpListener::bind(address).await;
    }
    for port in 30050..30100 {
        match TcpListener::bind(SocketAddr::new(ip, port)).await {
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
            result => return result,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "AutoChess TCP ports unavailable",
    ))
}

pub async fn serve(listener: TcpListener, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
    tracing::info!(address = %listener.local_addr()?, "AutoChess TCP listener ready");
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = accepted?;
                let Ok(permit) = permits.clone().try_acquire_owned() else { continue; };
                let state = state.clone();
                connections.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = connection(stream, clock, &state).await {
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

struct Ticket<'a> {
    join: JoinRequest<'a>,
    team: bool,
}

impl Ticket<'_> {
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
        let (reply, response) = oneshot::channel();
        state
            .handle_for(self.join.uid)
            .send(ShardRequest::AutoChess {
                uid: self.join.uid.to_owned(),
                now: clock.server_time_seconds(),
                action: "socket",
                args,
                reply,
            })
            .map_err(|_| io::Error::other("AutoChess player shard unavailable"))?;
        let response = time::timeout(JOIN_TIMEOUT, response)
            .await?
            .map_err(|_| io::Error::other("AutoChess player shard closed"))?
            .map_err(|error| {
                let kind = if error.status < 500 {
                    io::ErrorKind::InvalidInput
                } else {
                    io::ErrorKind::Other
                };
                io::Error::new(kind, String::from_utf8_lossy(&error.body).into_owned())
            })?;
        serde_json::from_slice(&response.bytes).map_err(io::Error::other)
    }

    fn project(&self, snapshot: &Value, initial: bool) -> io::Result<Frame> {
        if self.team {
            projection::team_status(snapshot)
        } else {
            projection::battle_status(
                snapshot,
                if initial {
                    BattleProjection::Initial
                } else {
                    BattleProjection::Phase
                },
            )
        }
    }
}

async fn connection(stream: TcpStream, clock: Clock, state: &ServerState) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = stream.into_split();
    let Some(frame) =
        time::timeout(JOIN_TIMEOUT, codec::read_frame(&mut reader, MAX_PAYLOAD)).await??
    else {
        return Ok(());
    };
    if frame.message_id != wire::JOIN_UP {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "AutoChess join required",
        ));
    }
    let join = JoinRequest::decode(&frame.body)?;
    let team = join.server_id.starts_with("ac-team-");
    let valid_shape = (team || join.server_id.starts_with("ac-scene-"))
        && join.server_id.len() <= 25
        && join.server_token.len() == 32
        && join
            .server_token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit());
    let ticket = Ticket { join, team };
    let joined = if valid_shape && state.autochess_uid_is_valid(ticket.join.uid) {
        ticket
            .command(state, clock, "connect", json!({}))
            .await
            .ok()
    } else {
        None
    };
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
    send(&mut writer, ticket.project(&snapshot, true)?).await?;

    let mut ticks = time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut boss_tick = time::interval(Duration::from_millis(BOSS_STEP_MS));
    boss_tick.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let mut next_step = 0;
    loop {
        let frame = {
            let read = time::timeout(IDLE_TIMEOUT, codec::read_frame(&mut reader, MAX_PAYLOAD));
            tokio::pin!(read);
            loop {
                tokio::select! {
                    result = &mut read => break result??,
                    _ = boss_tick.tick(), if is_boss_battle(&snapshot) => {
                        let reduce_time = number(&snapshot["current"], "bossReduceSeconds");
                        let elapsed_ms = i64::from(next_step) * BOSS_STEP_MS as i64;
                        if reduce_time > 0 && elapsed_ms >= reduce_time * 1000 && elapsed_ms % 1000 == 0
                            && i64::from(next_step) >= number(&snapshot["boss"], "lastSavedStep")
                        {
                            snapshot = ticket.command(state, clock, "bossAdvance", json!({"step": next_step})).await?;
                        }
                        send(&mut writer, boss_step(&snapshot, next_step)?).await?;
                        next_step += 1;
                        if !is_boss_battle(&snapshot) {
                            send(&mut writer, ticket.project(&snapshot, false)?).await?;
                            next_step = 0;
                        }
                    }
                    _ = ticks.tick() => {
                        let end = number(&snapshot, "deadline");
                        if end > 0 && clock.server_time_seconds() >= end {
                            let updated = ticket.command(state, clock, "tick", json!({})).await?;
                            send(&mut writer, ticket.project(&updated, false)?).await?;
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
            let mut heartbeat = Heartbeat::decode(&frame.body)?;
            heartbeat.time = clock.server_time_seconds();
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
                let card = if uid == ticket.join.uid {
                    snapshot["profile"].to_string()
                } else {
                    "{}".to_owned()
                };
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
                    send(&mut writer, team_frame(TeamNotification::Leave)?).await?;
                    return Ok(());
                }
                Ok(updated) => {
                    snapshot = updated;
                    send(&mut writer, ticket.project(&snapshot, false)?).await?;
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    send(&mut writer, ticket.project(&snapshot, false)?).await?;
                }
                Err(error) => return Err(error),
            }
        } else {
            let Some(request) = BattleRequest::decode(frame.message_id, &frame.body)? else {
                continue;
            };
            if let BattleRequest::BossHistory { sequence } = request {
                let end = next_step;
                let start = sequence.max(0).min(end);
                for start in (start..end).step_by(128) {
                    let end = end.min(start + 128);
                    let actions: Vec<_> = (start..end)
                        .map(|step| actions_at(&snapshot, step))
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
                        &mut writer,
                        Frame {
                            message_id: wire::BATTLE_BOSS_HISTORY_DN,
                            body: battle_protocol::encode_battle_history(&steps)?,
                        },
                    )
                    .await?;
                }
                continue;
            }
            let (command, mut args, kind) = battle_command(request);
            if matches!(kind, Reply::BossActions) {
                args["step"] = json!(next_step);
            }
            match ticket.command(state, clock, command, args).await {
                Ok(updated) => {
                    let changed = updated != snapshot;
                    let was_boss = is_boss_battle(&snapshot);
                    snapshot = updated;
                    if !was_boss && is_boss_battle(&snapshot) {
                        boss_tick.reset_immediately();
                    }
                    let frame = match kind {
                        Reply::Phase if changed => Some(ticket.project(&snapshot, false)?),
                        Reply::Phase => None,
                        Reply::BossActions if was_boss && !is_boss_battle(&snapshot) => {
                            send(&mut writer, boss_step(&snapshot, next_step)?).await?;
                            next_step = 0;
                            Some(ticket.project(&snapshot, false)?)
                        }
                        Reply::BossActions => None,
                        Reply::Preparation => Some(projection::battle_status(
                            &snapshot,
                            BattleProjection::Preparation,
                        )?),
                        Reply::Position => Some(projection::battle_status(
                            &snapshot,
                            BattleProjection::Position,
                        )?),
                        Reply::Purchase(id) => Some(projection::battle_status(
                            &snapshot,
                            BattleProjection::Purchase(id),
                        )?),
                        Reply::Frozen(frozen) => Some(Frame {
                            message_id: wire::BATTLE_SHOP_FROZEN_DN,
                            body: battle_protocol::encode_shop_frozen(0, frozen),
                        }),
                    };
                    if let Some(frame) = frame {
                        send(&mut writer, frame).await?;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    if let Reply::Purchase(id) = kind {
                        send(
                            &mut writer,
                            Frame {
                                message_id: wire::BATTLE_SHOP_BUY_DN,
                                body: PreparationStatus::encode_purchase_response(
                                    id,
                                    PurchaseResult::Failed,
                                    None,
                                )?,
                            },
                        )
                        .await?;
                    } else if !matches!(kind, Reply::BossActions) {
                        send(&mut writer, ticket.project(&snapshot, false)?).await?;
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}

fn is_boss_battle(snapshot: &Value) -> bool {
    string(snapshot, "phase") == "battle" && !snapshot["boss"].is_null()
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

fn team_frame(notification: TeamNotification<'_>) -> io::Result<Frame> {
    Ok(Frame {
        message_id: notification.message_id(),
        body: notification.encode()?,
    })
}

fn team_command(request: TeamRequest<'_>) -> Option<(&'static str, Value)> {
    Some(match request {
        TeamRequest::Leave => ("leave", json!({})),
        TeamRequest::EnemyAssignReady { ready } => ("enemyAssignReady", json!({"ready": ready})),
        TeamRequest::ChooseStrategy {
            skip: false,
            strategy,
        } => ("chooseStrategy", json!({"strategy": strategy})),
        TeamRequest::DiyChooseReady {
            selected_identifiers,
        } => (
            "diyChooseReady",
            json!({"identifiers": selected_identifiers}),
        ),
        _ => return None,
    })
}

enum Reply {
    Phase,
    BossActions,
    Preparation,
    Position,
    Purchase(i32),
    Frozen(bool),
}

fn battle_command(request: BattleRequest<'_>) -> (&'static str, Value, Reply) {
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
            escaped_instance_ids,
            ..
        } => (
            "selfBattleFinish",
            json!({"round": round, "escaped": escaped_instance_ids}),
            Reply::Phase,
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
                Reply::Position,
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
                json!({"sequence": sequence, "playerIndex": player_index, "actions": actions}),
                Reply::BossActions,
            )
        }
        BattleRequest::BossHistory { .. } => unreachable!("history is a socket projection"),
        BattleRequest::Pause => ("pause", json!({}), Reply::Phase),
        BattleRequest::Resume => ("resume", json!({}), Reply::Phase),
        BattleRequest::Quit => ("quit", json!({}), Reply::Phase),
    }
}
