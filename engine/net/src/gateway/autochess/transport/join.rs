use super::*;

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

pub(super) async fn connection(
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
