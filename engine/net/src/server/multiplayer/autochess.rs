pub(in crate::server) mod verify1;

use dtnext_rules::autochess::chess_pool::system_assist_chess_id;
use dtnext_rules::social::Friend;
use dtnext_shard::player_ops::autochess::{AutoChess, AutoChessVerify1};
use serde_json::{json, Value};

use crate::server::bindings::PlayerResponse;
use crate::server::{
    assist::{select_strangers, set_relationship},
    bad_request, send_to_shard, service_unavailable, shard_reply, PostContext,
};

pub(super) async fn invite(
    ctx: &PostContext<'_>,
    uid: &str,
    activity: &str,
    action: &'static str,
    mut args: Value,
) -> PlayerResponse {
    args["phaseNow"] = json!(ctx.clock.phase_time_seconds());
    args["activityId"] = json!(activity);
    args["legacySeason"] = json!(dtnext_rules::autochess::data::is_legacy_activity(activity));
    let result = send_to_shard(ctx.state, uid, ctx.now, AutoChess { action, args }).await;
    shard_reply(result, 200)
}

crate::server::bindings::json_commands! {
    autochess => call execute(path);
    handle get_friend_char_assist_list(ctx, req) =>
        AssistMode::Season.list(&ctx, &req.act_id, &req.char_id).await;
    handle set_chess_pool_assist(ctx, req) =>
        AssistMode::Season.set(&ctx, &req.act_id, &req.assist_chess_id, req.assist_uid).await;
}

fn legacy_season(ctx: &PostContext<'_>) -> bool {
    ctx.endpoint.path.starts_with("/activity/autochessSeason/")
}

async fn execute(
    ctx: &PostContext<'_>,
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
    if legacy_season(ctx) {
        args["legacySeason"] = json!(true);
    }
    if matches!(action, "createTeam" | "joinTeam" | "startMatch") {
        args["releaseHint"] = json!(ctx.state.observed_build(&ctx.uid));
    }
    args["phaseNow"] = json!(ctx.clock.phase_time_seconds());
    let out = ctx.player().dispatch(AutoChess { action, args }).await;
    shard_reply(out, 200)
}

#[derive(Clone, Copy)]
pub(super) enum AssistMode {
    Season,
    Verify1,
}

impl AssistMode {
    pub(super) async fn list(
        self,
        ctx: &PostContext<'_>,
        activity: &str,
        character: &str,
    ) -> PlayerResponse {
        if character.is_empty() {
            return bad_request();
        }
        let friends = ctx.state.social.read(|social| {
            social.friends(&ctx.uid).iter().filter(|friend| friend.uid != ctx.uid).cloned().collect()
        });
        let mut query = json!({"actId": activity, "charId": character});
        let entries = match self {
            Self::Season => {
                query["legacySeason"] = json!(legacy_season(ctx));
                assist_list(ctx, friends, &query).await
            }
            Self::Verify1 => verify1::assist_list(ctx, friends, &query).await,
        };
        let mut args = match self {
            Self::Season => json!({"actId": activity}),
            Self::Verify1 => query,
        };
        args["assistList"] = match entries {
            Ok(entries) => Value::Array(entries),
            Err(response) => return response,
        };
        self.submit(ctx, "getFriendCharAssistList", args).await
    }

    pub(super) async fn set(
        self,
        ctx: &PostContext<'_>,
        activity: &str,
        chess: &str,
        lender: String,
    ) -> PlayerResponse {
        let system_chess = match self {
            Self::Season => system_assist_chess_id(&lender),
            Self::Verify1 => None,
        };
        if lender == ctx.uid
            || system_chess.is_some_and(|id| id != chess)
            || (system_chess.is_none() && !ctx.state.autochess_uid_is_valid(&lender))
            || chess.is_empty()
        {
            return bad_request();
        }
        let alias = ctx.state.social.read(|social| {
            social.friend(&ctx.uid, &lender).map(|friend| friend.alias.clone())
        });
        let alias = match (self, alias) {
            (Self::Verify1, None) => return bad_request(),
            (_, alias) => alias.unwrap_or_default(),
        };
        let mut args = json!({"actId": activity, "assistChessId": chess});
        if matches!(self, Self::Season) {
            args["assistUid"] = json!(lender);
            args["legacySeason"] = json!(legacy_season(ctx));
        }
        let player = system_chess.is_none().then_some(lender.as_str());
        let mut candidate = match self.candidate(ctx, player, &args).await {
            Ok(candidate) => candidate,
            Err(response) => return response,
        };
        let valid = match self {
            Self::Season => candidate["slot"].is_object(),
            Self::Verify1 => candidate["slot"]["assistInfo"].is_object(),
        };
        if !valid {
            return bad_request();
        }
        candidate["slot"]["assistInfo"]["alias"] = Value::String(alias);
        match self {
            Self::Season => args["candidate"] = candidate,
            Self::Verify1 => {
                args["assistUid"] = Value::String(lender);
                args["assistSlot"] = candidate["slot"].take();
            }
        }
        self.submit(ctx, "setChessPoolAssist", args).await
    }

    pub(super) async fn candidate(
        self,
        ctx: &PostContext<'_>,
        lender: Option<&str>,
        query: &Value,
    ) -> Result<Value, PlayerResponse> {
        let (uid, action) = match lender {
            Some(uid) => (uid, "assistCandidate"),
            None => (ctx.uid.as_str(), "systemAssistCandidate"),
        };
        let args = query.clone();
        let result = match self {
            Self::Season => send_to_shard(ctx.state, uid, ctx.now, AutoChess { action, args }).await,
            Self::Verify1 => send_to_shard(ctx.state, uid, ctx.now, AutoChessVerify1 { action, args }).await,
        };
        super::decode_reply(result, None)
    }

    async fn submit(self, ctx: &PostContext<'_>, action: &'static str, args: Value) -> PlayerResponse {
        match self {
            Self::Season => execute(ctx, action, args).await,
            Self::Verify1 => ctx.player().execute(AutoChessVerify1 { action, args }).await,
        }
    }
}

async fn assist_list(
    ctx: &PostContext<'_>,
    friends: Vec<Friend>,
    query: &Value,
) -> Result<Vec<Value>, PlayerResponse> {
    let uid = ctx.uid.as_str();
    let registered = ctx.state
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
        let mut candidate = AssistMode::Season.candidate(ctx, Some(lender), query).await?;
        if let Some(entry) = candidate.get_mut("entry") {
            set_relationship(entry, alias, friend, !friend);
            entry["isStarFriend"] = json!(star);
            entries.push(entry.take());
        }
    }
    if entries.is_empty() {
        let mut candidate = AssistMode::Season.candidate(ctx, None, query).await?;
        if let Some(entry) = candidate.get_mut("entry") {
            entries.push(entry.take());
        }
    }
    Ok(entries)
}
