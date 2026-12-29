mod images;
mod invites;
mod review;

pub(super) use images::pixel;
pub(crate) use images::{download, get_pixel_art, save_pixel_art};
pub(crate) use invites::{process_invite, refresh_invites, send_invite};
pub(crate) use review::review_pixel_art;

use super::request;
use crate::server::bindings::PlayerResponse;
use crate::server::{bad_request, json_status, service_unavailable, shard_reply, PostContext};
use crate::ServerState;
use bytes::Bytes;
use dtnext_contract::encode::EMPTY_DELTA;
use dtnext_contract::{request as contract, response};
use dtnext_shard::{player_ops::arkhub::ArkhubCommand, ARKHUB_ACTIVITY_ID};
use hyper::{Response, StatusCode};
use serde_json::{json, Value};

pub(crate) const BODY_LIMIT: usize = 32 * 1024;
const PIXEL_LIMIT: usize = 100;

pub(crate) async fn enter_hall(
    ctx: PostContext<'_>,
    args: contract::ActArkhubEnterHallRequest,
) -> PlayerResponse {
    hall_request(ctx, &args.activity_id, "enterHall").await
}

pub(crate) async fn sync_info(
    ctx: PostContext<'_>,
    args: contract::ActArkhubSyncInfoRequest,
) -> PlayerResponse {
    hall_request(ctx, &args.activity_id, "syncInfo").await
}

async fn hall_request(
    ctx: PostContext<'_>,
    activity_id: &str,
    action: &'static str,
) -> PlayerResponse {
    if activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let Some((endpoint, port)) = ctx.state.arkhub.endpoint.parts(ctx.host()) else {
        return service_unavailable();
    };
    let args = json!({"endpoint": endpoint, "port": port});
    http(&ctx, action, args).await
}

pub(crate) async fn get_friend_uid_list(
    ctx: PostContext<'_>,
    args: contract::ActArkhubGetFriendUidListRequest,
) -> PlayerResponse {
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let args = json!({"friendUidList": ctx.state.social.read(|social| social.friend_ids(ctx.uid.as_str()))});
    http(&ctx, "getFriendUidList", args).await
}

pub(crate) async fn set_secretary(
    ctx: PostContext<'_>,
    args: contract::ActArkhubSetSecretaryRequest,
) -> PlayerResponse {
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let args = json!({"secretary": args.secretary, "secretarySkinId": args.secretary_skin_id, "secretarySkinSp": args.secretary_skin_sp.unwrap_or_default()});
    http(&ctx, "setSecretary", args).await
}

pub(crate) async fn set_squad(
    ctx: PostContext<'_>,
    args: contract::ActArkhubSetSquadRequest,
) -> PlayerResponse {
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let args = json!({"index": args.index.unwrap_or(0), "slots": args.slots});
    http(&ctx, "setSquad", args).await
}

pub(crate) async fn report(
    ctx: PostContext<'_>,
    args: contract::ActivityReportPlayerRequest,
) -> PlayerResponse {
    if args.activity_id != ARKHUB_ACTIVITY_ID || args.uid == ctx.uid.as_str() {
        return bad_request();
    }
    let args = json!({"uid": args.uid, "reasons": args.reasons});
    http(&ctx, "report", args).await
}

async fn http(ctx: &PostContext<'_>, action: &'static str, args: Value) -> PlayerResponse {
    shard_reply(
        request(
            ctx.state,
            &ctx.uid,
            ctx.now,
            ArkhubCommand::Http { action, args },
        )
        .await,
        200,
    )
}

fn status_response(status: StatusCode) -> PlayerResponse {
    Response::builder()
        .status(status)
        .body(Bytes::new())
        .expect("valid pixel status")
}
