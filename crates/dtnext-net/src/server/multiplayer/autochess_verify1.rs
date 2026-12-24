use dtnext_contract::request;
use dtnext_shard::player_ops::autochess::AutoChessVerify1;
use serde_json::{json, Value};

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, send_to_shard, service_unavailable, PostContext};
use crate::state::ServerState;

crate::bindings::json_commands! {
    autochess_verify1 => operation AutoChessVerify1(path);
    manual [get_friend_char_assist_list, set_chess_pool_assist];
}

pub(crate) async fn get_friend_char_assist_list(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessGetFriendAssistListRequest,
) -> PlayerResponse {
    let player = ctx.player();
    if request.char_id.is_empty() {
        return bad_request();
    }
    let mut args = json!({"actId": request.act_id, "charId": request.char_id});
    match assist_list(&ctx.state, player.uid, player.now, &args).await {
        Ok(entries) => args["assistList"] = Value::Array(entries),
        Err(response) => return response,
    }
    player
        .execute(AutoChessVerify1 {
            action: "getFriendCharAssistList",
            args,
        })
        .await
}

pub(crate) async fn set_chess_pool_assist(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessSetFriendAssistRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let now = player.now;
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    let lender = &request.assist_uid;
    if lender == uid
        || !state.autochess_uid_is_valid(lender)
        || request.assist_chess_id.is_empty()
    {
        return bad_request();
    }
    let Some(alias) = state.social.read(|social| {
        social
            .friends(uid)
            .iter()
            .find(|friend| &friend.uid == lender)
            .map(|friend| friend.alias.clone())
    }) else {
        return bad_request();
    };
    let mut args = json!({"actId": request.act_id, "assistChessId": request.assist_chess_id});
    let mut candidate = match assist_candidate(state, lender, now, &args).await {
        Ok(candidate) if candidate["slot"]["assistInfo"].is_object() => candidate,
        Ok(_) => return bad_request(),
        Err(response) => return response,
    };
    let mut slot = candidate["slot"].take();
    slot["assistInfo"]["alias"] = Value::String(alias);
    args["assistUid"] = Value::String(request.assist_uid);
    args["assistSlot"] = slot;
    player
        .execute(AutoChessVerify1 {
            action: "setChessPoolAssist",
            args,
        })
        .await
}

async fn assist_candidate(
    state: &ServerState,
    uid: &str,
    now: i64,
    args: &Value,
) -> Result<Value, PlayerResponse> {
    let result = send_to_shard(
        state,
        uid,
        now,
        AutoChessVerify1 {
            action: "assistCandidate",
            args: args.clone(),
        },
    )
    .await;
    super::decode_reply(result, None)
}

async fn assist_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    query: &Value,
) -> Result<Vec<Value>, PlayerResponse> {
    let friends = state.social.read(|social| {
        social
            .friends(uid)
            .iter()
            .filter(|friend| friend.uid != uid)
            .map(|friend| (friend.uid.clone(), friend.alias.clone()))
            .collect::<Vec<_>>()
    });
    let mut entries = Vec::new();
    for (friend, alias) in friends {
        if !state.autochess_uid_is_valid(&friend) {
            continue;
        }
        let mut candidate = assist_candidate(state, &friend, now, query).await?;
        if candidate.is_null() {
            continue;
        }
        let Some(rank) = candidate["rank"].as_i64() else {
            return Err(service_unavailable());
        };
        let Some(entry) = candidate.get_mut("entry").filter(|entry| entry.is_object()) else {
            return Err(service_unavailable());
        };
        entry["aliasName"] = Value::String(alias);
        entry["isFriend"] = json!(true);
        entry["canRequestFriend"] = json!(false);
        entries.push((rank, friend, entry.take()));
    }
    entries.sort_unstable_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    Ok(entries
        .into_iter()
        .take(10)
        .map(|(_, _, entry)| entry)
        .collect())
}
