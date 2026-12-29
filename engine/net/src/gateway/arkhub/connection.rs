use super::messages::*;
use super::wire::{self, Frame, ProtoBuilder};
use super::{
    command, fields, invalid, pheromone, pixel, play, scene, Context, Packet, Session, IO_TIMEOUT,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::Duration;
use tokio::net::{tcp::OwnedReadHalf, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

async fn read_frames(mut stream: OwnedReadHalf, incoming: mpsc::Sender<io::Result<Frame>>) {
    loop {
        let result = match tokio::time::timeout(IO_TIMEOUT, wire::read_frame(&mut stream)).await {
            Ok(Ok(Some(frame))) => Ok(frame),
            Ok(Ok(None)) => break,
            Ok(Err(error)) => Err(error),
            Err(error) => Err(io::Error::from(error)),
        };
        let failed = result.is_err();
        if incoming.send(result).await.is_err() || failed {
            break;
        }
    }
}

pub(super) async fn run(stream: TcpStream, context: &Context) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (read, mut write) = stream.into_split();
    let (incoming, mut frames) = mpsc::channel(4);
    let mut reader = JoinSet::new();
    reader.spawn(read_frames(read, incoming));
    let (sender, mut notifications) = mpsc::channel(32);
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let login_timeout = tokio::time::sleep(IO_TIMEOUT);
    tokio::pin!(login_timeout);
    let mut session = Session::default();
    let mut known = BTreeMap::new();
    let mut known_spawns = BTreeSet::new();
    loop {
        let output = tokio::select! {
            _ = &mut login_timeout, if session.uid.is_empty() => return Err(io::ErrorKind::TimedOut.into()),
            received = frames.recv() => {
                let Some(frame) = received else { return Ok(()) };
                let frame = frame?;
                let room = session.scene.room.clone();
                let map = session.map_id;
                // 选房后仍可能等待分片写入首次引导或建房冷却。名额保留到会场状态发布。
                let _entry = (frame.main_id == GAMEPLAY_MAIN_ID
                    && matches!(frame.sub_id, ENTER_SCENE_REQ | CHANGE_SCENE_REQ))
                    .then(|| context.state.arkhub.room_entry(&session.uid));
                let output = receive(&mut session, context, &frame).await?;
                if !session.uid.is_empty() && !context.state.arkhub.publish(&session, &sender) {
                    return Ok(());
                }
                if room != session.scene.room || map != session.map_id || !session.entered {
                    known.clear();
                    known_spawns.clear();
                }
                output
            }
            Some(mut packet) = notifications.recv(), if !session.uid.is_empty() => {
                if !context.state.arkhub.current(&session) {
                    return Ok(());
                }
                if refresh_following(&mut session, context, &mut packet).await?
                    && !context.state.arkhub.publish(&session, &sender)
                {
                    return Ok(());
                }
                vec![packet]
            }
            _ = tick.tick(), if session.entered => {
                if !context.state.arkhub.current(&session) {
                    return Ok(());
                }
                let mut output = scene::sync_peers(&session, context, &mut known);
                output.extend(pheromone::sync(context, &session, &mut known_spawns));
                output.extend(play::poll_duel(&mut session, context).await);
                if !context.state.arkhub.publish(&session, &sender) {
                    return Ok(());
                }
                output
            },
        };
        for Packet {
            main_id,
            sub_id,
            body,
        } in output
        {
            tokio::time::timeout(
                IO_TIMEOUT,
                wire::write_frame(&mut write, main_id, sub_id, &body),
            )
            .await??;
        }
    }
}

async fn refresh_following(
    session: &mut Session,
    context: &Context,
    packet: &mut Packet,
) -> io::Result<bool> {
    if packet.sub_id != CREATURE_ALTER_NOTIFY || fields(&packet.body)?.num(5) != Some(0) {
        return Ok(false);
    }
    if let Some(dex) = command(context, &session.uid, "profileDex", Value::Null).await {
        session.scene.following_template = play::number(&dex, "followingCreatureTemplateId");
        if let Some(current) = dex["followingCreatureUniqueId"]
            .as_u64()
            .filter(|&id| id > 0)
        {
            let mut field = ProtoBuilder::new();
            field.varint(5, current);
            packet.body.extend_from_slice(field.as_slice());
        }
    }

    Ok(true)
}

async fn receive(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let previous = session.scene.position;
    let mut output = handle_frame(session, context, frame).await?;
    if frame.main_id == GAMEPLAY_MAIN_ID && frame.sub_id == MOVE_REQ && output.is_empty() {
        output.extend(play::walk_for_encounter(session, context, previous).await);
    }

    Ok(output)
}

async fn handle_frame(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    if !session.uid.is_empty() && !context.state.arkhub.current(session) {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "ArkHub session superseded",
        ));
    }
    match frame.main_id {
        LOGIN_MAIN_ID if session.uid.is_empty() => login(context, session, frame).await,
        PING if frame.sub_id == 0 && frame.body.len() == 8 => {
            let mut body = frame.body.clone();
            let now = context.clock.server_time_seconds().max(0) as u64;
            body.extend_from_slice(&now.saturating_mul(1000).to_be_bytes());
            Ok(vec![Packet {
                main_id: PONG,
                sub_id: 0,
                body,
            }])
        }
        GAMEPLAY_MAIN_ID if !session.uid.is_empty() => gameplay(context, session, frame).await,
        _ => Ok(Vec::new()),
    }
}

async fn login(context: &Context, session: &mut Session, frame: &Frame) -> io::Result<Vec<Packet>> {
    let (is_login, sub_id) = match frame.sub_id {
        USER_LOGIN_REQ => (true, USER_LOGIN_RESP),
        USER_RECONNECT_REQ => (false, USER_RECONNECT_RESP),
        _ => return Err(invalid()),
    };
    let body = fields(&frame.body)?;
    let mut response = ProtoBuilder::new();
    let authenticated = body
        .string(1)
        .zip(body.string(2))
        .filter(|(uid, _)| is_login || (!uid.is_empty() && uid.len() <= 64))
        .and_then(|(uid, token)| {
            context
                .state
                .arkhub
                .authenticate(&context.state, uid, token, is_login)
        });
    if let Some(restored) = authenticated {
        *session = restored;
        response.varint(1, 100);
        if is_login {
            response.varint(2, 2000).string(3, &session.token);
        } else {
            response.string(2, &session.token);
        }
    } else {
        response.varint(1, 101);
    }
    let mut output = vec![Packet {
        main_id: LOGIN_MAIN_ID,
        sub_id,
        body: response.into_bytes(),
    }];
    if !is_login && session.entered {
        output.push(scene::reconnect(session, context).await);
        output.extend(play::resume_duel(session, context).await);
    }
    Ok(output)
}

async fn gameplay(
    context: &Context,
    session: &mut Session,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    if let Some(output) = scene::dispatch(session, context, frame).await? {
        return Ok(output);
    }
    if session.entered {
        if let Some(output) = pixel::dispatch(session, context, frame).await? {
            return Ok(output);
        }
        if let Some(output) = play::dispatch(session, context, frame).await? {
            return Ok(output);
        }
    }
    tracing::debug!(
        sub_id = format_args!("{:#x}", frame.sub_id),
        "unhandled ArkHub frame"
    );
    Ok(Vec::new())
}
