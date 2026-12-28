use dtnext_contract::request;
use dtnext_rules::autochess::chess_pool::system_assist_chess_id;
use dtnext_rules::social::Friend;
use dtnext_shard::player_ops::autochess::{AutoChess, AutoChessVerify1};
use serde_json::{json, Value};

use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use crate::server::{
    assist::{select_strangers, set_relationship},
    bad_request, send_to_shard, service_unavailable, shard_reply,
};
use crate::state::ServerState;

pub(super) async fn invite(
    state: &ServerState,
    uid: &str,
    activity: &str,
    now: i64,
    action: &'static str,
    mut args: Value,
) -> PlayerResponse {
    args["activityId"] = json!(activity);
    args["legacySeason"] = json!(dtnext_rules::autochess::data::is_legacy_activity(activity));
    let result = send_to_shard(state, uid, now, AutoChess { action, args }).await;
    shard_reply(result, 200)
}

crate::bindings::json_commands! {
    autochess => call execute(path);
    manual [get_friend_char_assist_list, set_chess_pool_assist];
}

pub(crate) async fn get_friend_char_assist_list(
    ctx: PostContext<'_>,
    request: request::AutoChessGetFriendAssistListRequest,
) -> PlayerResponse {
    let now = ctx.now;
    if request.char_id.is_empty() {
        return bad_request();
    }
    let lookup = json!({
        "actId": request.act_id,
        "charId": request.char_id,
        "legacySeason": ctx.endpoint.path.starts_with("/activity/autochessSeason/"),
    });
    let entries = match assist_list(ctx.state, ctx.uid.as_str(), now, &lookup).await {
        Ok(entries) => entries,
        Err(response) => return response,
    };
    let mut args = json!({"actId": request.act_id});
    args["assistList"] = Value::Array(entries);
    execute(&ctx, now, "getFriendCharAssistList", args).await
}

pub(crate) async fn set_chess_pool_assist(
    ctx: PostContext<'_>,
    request: request::AutoChessSetFriendAssistRequest,
) -> PlayerResponse {
    let now = ctx.now;
    let uid = ctx.uid.as_str();
    let state = ctx.state;
    let lender = &request.assist_uid;
    let system_chess_id = system_assist_chess_id(lender);
    let system = system_chess_id.is_some();
    if lender == uid
        || system_chess_id.is_some_and(|id| id != request.assist_chess_id)
        || (!system && !state.autochess_uid_is_valid(lender))
        || request.assist_chess_id.is_empty()
    {
        return bad_request();
    }
    let alias = friend_alias(state, uid, lender).unwrap_or_default();
    let mut args = json!({
        "actId": request.act_id,
        "assistChessId": request.assist_chess_id,
        "assistUid": lender,
        "legacySeason": ctx.endpoint.path.starts_with("/activity/autochessSeason/"),
    });
    let (source, target) = if system {
        (AssistSource::System, uid)
    } else {
        (AssistSource::Player, lender.as_str())
    };
    let mut candidate = match source.candidate(state, target, now, &args).await {
        Ok(candidate) if candidate["slot"].is_object() => candidate,
        Ok(_) => return bad_request(),
        Err(response) => return response,
    };
    candidate["slot"]["assistInfo"]["alias"] = Value::String(alias);
    args["candidate"] = candidate;
    execute(&ctx, now, "setChessPoolAssist", args).await
}

async fn execute(
    ctx: &PostContext<'_>,
    now: i64,
    action: &'static str,
    mut args: Value,
) -> PlayerResponse {
    match action {
        "syncInfo" | "queryMatch" => {
            args["serverAddress"] = json!(ctx.state.autochess.hostname(ctx.host()))
        }
        // 组队和重连须下发本实例地址，不能沿用房主或重启前的地址。
        "createTeam" | "joinTeam" | "startMatch" | "getSceneInfo" => {
            let Some(address) = ctx.state.autochess.hostname(ctx.host()) else {
                return service_unavailable();
            };
            args["serverAddress"] = json!(address);
        }
        _ => {}
    }
    if ctx.endpoint.path.starts_with("/activity/autochessSeason/") {
        args["legacySeason"] = json!(true);
    }
    if matches!(action, "createTeam" | "joinTeam" | "startMatch") {
        args["releaseHint"] = json!(ctx.state.observed_build(&ctx.uid));
    }
    args["phaseNow"] = json!(ctx.clock.phase_time_seconds());
    let out = send_to_shard(ctx.state, &ctx.uid, now, AutoChess { action, args }).await;
    shard_reply(out, 200)
}

pub(super) fn friend_alias(state: &ServerState, uid: &str, lender: &str) -> Option<String> {
    state.social.read(|social| social.friend(uid, lender).map(|friend| friend.alias.clone()))
}

pub(super) fn assist_friends(state: &ServerState, uid: &str) -> Vec<Friend> {
    state.social.read(|social| {
        social.friends(uid).iter().filter(|friend| friend.uid != uid).cloned().collect()
    })
}

pub(super) enum AssistSource {
    Player,
    System,
    Verify1,
}

impl AssistSource {
    pub(super) async fn candidate(
        self,
        state: &ServerState,
        uid: &str,
        now: i64,
        args: &Value,
    ) -> Result<Value, PlayerResponse> {
        let args = args.clone();
        let result = match self {
            Self::Verify1 => {
                let command = AutoChessVerify1 { action: "assistCandidate", args };
                send_to_shard(state, uid, now, command).await
            }
            Self::Player | Self::System => {
                let action = if matches!(self, Self::System) { "systemAssistCandidate" } else { "assistCandidate" };
                send_to_shard(state, uid, now, AutoChess { action, args }).await
            }
        };
        super::decode_reply(result, None)
    }
}

async fn assist_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    query: &Value,
) -> Result<Vec<Value>, PlayerResponse> {
    let friends = assist_friends(state, uid);
    let registered = state
        .router
        .registered_social_ids()
        .ok_or_else(service_unavailable)?;
    let excluded = friends
        .iter()
        .map(|friend| friend.uid.as_str())
        .chain(std::iter::once(uid));
    let public = select_strangers(&registered, excluded, 0, 20);
    let candidates = friends
        .iter()
        .map(|friend| (&friend.uid, true, friend.alias.as_str(), friend.star))
        .chain(public.map(|uid| (uid, false, "", false)));
    let mut entries = Vec::new();
    for (lender, friend, alias, star) in candidates {
        let mut candidate = AssistSource::Player.candidate(state, lender, now, query).await?;
        if let Some(entry) = candidate.get_mut("entry") {
            set_relationship(entry, alias, friend, !friend);
            entry["isStarFriend"] = json!(star);
            entries.push(entry.take());
        }
    }
    if entries.is_empty() {
        let mut candidate = AssistSource::System.candidate(state, uid, now, query).await?;
        if let Some(entry) = candidate.get_mut("entry") {
            entries.push(entry.take());
        }
    }
    Ok(entries)
}
