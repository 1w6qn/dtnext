use super::*;

pub(crate) async fn refresh_invites(state: &ServerState, uid: &str, now: i64) -> PlayerResponse {
    let command = ArkhubCommand::Http {
        action: "refreshHallInvites",
        args: json!({}),
    };
    shard_reply(request(state, uid, now, command).await, 200)
}

pub(crate) async fn send_invite(
    state: &ServerState,
    uid: &str,
    target: Option<&str>,
    now: i64,
) -> PlayerResponse {
    let Some(target) = target.filter(|target| !target.is_empty() && *target != uid) else {
        return bad_request();
    };
    let denied = || json_status(StatusCode::OK, response::invite_send_body(3, EMPTY_DELTA));
    let Some(room) = state.arkhub.hall_room(uid) else {
        return denied();
    };
    if !state.social.read(|social| social.has_friend(uid, target)) {
        return denied();
    }
    let command = ArkhubCommand::Gateway {
        action: "receiveHallInvite",
        args: json!({"fromUid": uid, "roomId": room.id}),
    };
    let result = request(state, target, now, command).await;
    match result {
        Some(Ok(reply)) => {
            let Some(result) = dtnext_json::from_slice::<Value>(&reply.bytes)
                .ok()
                .and_then(|value| value["result"].as_i64())
            else {
                return status_response(StatusCode::INTERNAL_SERVER_ERROR);
            };
            json_status(
                StatusCode::OK,
                response::invite_send_body(result, EMPTY_DELTA),
            )
        }
        failure => shard_reply(failure, 200),
    }
}

pub(crate) async fn process_invite(
    state: &ServerState,
    uid: &str,
    args: contract::ProcessInviteRequest,
    now: i64,
) -> PlayerResponse {
    let (Some(from), Some(index)) = (args.from_uid, args.from_idx) else {
        return bad_request();
    };
    let accept = args.operate == Some(1);
    let room = if accept && state.social.read(|social| social.has_friend(uid, &from)) {
        state.arkhub.hall_room(&from).map(|room| room.id)
    } else {
        None
    };
    let command = ArkhubCommand::Http {
        action: "processHallInvite",
        args: json!({"fromUid": from, "index": index, "accept": accept, "roomId": room}),
    };
    shard_reply(request(state, uid, now, command).await, 200)
}
