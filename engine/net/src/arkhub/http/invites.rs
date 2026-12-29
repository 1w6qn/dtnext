use super::*;

pub(crate) async fn refresh_invites(ctx: &PostContext<'_>) -> PlayerResponse {
    http(ctx, "refreshHallInvites", json!({})).await
}

pub(crate) async fn send_invite(
    ctx: &PostContext<'_>,
    target: &str,
) -> Result<i64, PlayerResponse> {
    let state = ctx.state;
    let uid = ctx.uid.as_str();
    let Some(room) = state.arkhub.hall_room(uid) else {
        return Ok(3);
    };
    if !state.social.read(|social| social.has_friend(uid, target)) {
        return Ok(3);
    }
    let command = ArkhubCommand::Gateway {
        action: "receiveHallInvite",
        args: json!({"fromUid": uid, "roomId": room.id}),
    };
    match request(state, target, ctx.now, command).await {
        Some(Ok(reply)) => dtnext_json::from_slice::<Value>(&reply.bytes)
            .ok()
            .and_then(|value| value["result"].as_i64())
            .ok_or_else(|| status_response(StatusCode::INTERNAL_SERVER_ERROR)),
        failure => Err(shard_reply(failure, 200)),
    }
}

pub(crate) async fn process_invite(
    ctx: &PostContext<'_>,
    from: &str,
    index: i64,
    accept: bool,
) -> PlayerResponse {
    let room = if accept && ctx.state.social.read(|social| social.has_friend(&ctx.uid, from)) {
        ctx.state.arkhub.hall_room(from).map(|room| room.id)
    } else {
        None
    };
    let args = json!({"fromUid": from, "index": index, "accept": accept, "roomId": room});
    http(ctx, "processHallInvite", args).await
}
