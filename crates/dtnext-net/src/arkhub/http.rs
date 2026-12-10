use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use dtnext_clock::Clock;
use dtnext_contract::{encode::EMPTY_DELTA, request as contract, response};
use dtnext_shard::player_ops::arkhub::ArkhubCommand;
use dtnext_shard::{ARKHUB_ACTIVITY_ID, ARKHUB_PIXEL_BYTES, ShardResult, arkhub_pixel_shard};
use http_body_util::Full;
use hyper::{Response, StatusCode};
use serde_json::{Map, Value, json};

use super::{request, send};
use crate::ServerState;
use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_status, service_unavailable, shard_reply};

pub(crate) const BODY_LIMIT: usize = 32 * 1024;
const PIXEL_LIMIT: usize = 100;

pub(crate) async fn enter_hall(
    ctx: PostContext<'_>,
    args: contract::ActArkhubEnterHallRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let Some((endpoint, port)) = ctx.state.arkhub().address(ctx.host) else {
        return service_unavailable();
    };
    let args = json!({"endpoint": endpoint, "port": port});
    http(&ctx, now, "enterHall", args).await
}

pub(crate) async fn sync_info(
    ctx: PostContext<'_>,
    args: contract::ActArkhubSyncInfoRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let Some((endpoint, port)) = ctx.state.arkhub().address(ctx.host) else {
        return service_unavailable();
    };
    let args = json!({"endpoint": endpoint, "port": port});
    http(&ctx, now, "syncInfo", args).await
}

pub(crate) async fn get_friend_uid_list(
    ctx: PostContext<'_>,
    args: contract::ActArkhubGetFriendUidListRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let args = json!({"friendUidList": ctx.state.social().read(|social| social.friend_ids(ctx.uid.as_str()))});
    http(&ctx, now, "getFriendUidList", args).await
}

pub(crate) async fn set_secretary(
    ctx: PostContext<'_>,
    args: contract::ActArkhubSetSecretaryRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let args = json!({"secretary": args.secretary, "secretarySkinId": args.secretary_skin_id, "secretarySkinSp": args.secretary_skin_sp.unwrap_or_default()});
    http(&ctx, now, "setSecretary", args).await
}

pub(crate) async fn set_squad(
    ctx: PostContext<'_>,
    args: contract::ActArkhubSetSquadRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let args = json!({"index": args.index.unwrap_or(0), "slots": args.slots});
    http(&ctx, now, "setSquad", args).await
}

pub(crate) async fn review_pixel_art(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    if !ctx.pixel_reviewer {
        return review_reply(StatusCode::FORBIDDEN, "没有画像审核权限");
    }
    review(&ctx.state, ctx.clock.server_time_seconds(), &body).await
}

pub(crate) async fn report(
    ctx: PostContext<'_>,
    args: contract::ActivityReportPlayerRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    if args.uid == ctx.uid.as_str() {
        return bad_request();
    }
    let args = json!({"uid": args.uid, "reasons": args.reasons});
    http(&ctx, now, "report", args).await
}

pub(crate) async fn get_pixel_art(
    ctx: PostContext<'_>,
    args: contract::ActArkhubGetPixelArtRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let state = ctx.state.as_ref();
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let Ok(ids) = serde_json::from_value::<Vec<u64>>(args.pixel_art_ids) else {
        return bad_request();
    };
    if ids.len() > PIXEL_LIMIT || ids.contains(&0) {
        return bad_request();
    }
    let Ok(base) = state
        .arkhub_pixel_public_origin
        .clone()
        .map_or_else(|| url::Url::parse(ctx.origin.as_str()), Ok)
    else {
        return bad_request();
    };
    if !matches!(base.scheme(), "http" | "https")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.host().is_none()
    {
        return bad_request();
    }
    let mut images = Map::new();
    for id in ids.into_iter().collect::<std::collections::BTreeSet<_>>() {
        let row = match read_pixel(state, id, now, false, true).await {
            Ok(row) => row,
            Err(status) => return status_response(status),
        };
        let Some(row) = row else { continue };
        let owner = row["uid"] == ctx.uid.as_str();
        let status = dtnext_rules::arkhub::pixel_status(&row);
        if status == 2 {
            if owner || row["wasPublic"] == true {
                images.insert(id.to_string(), json!({"url": "", "isBanned": true}));
            }
            continue;
        }
        if owner || dtnext_rules::arkhub::pixel_public(&row) {
            let Some(token) = row["downloadKey"].as_str().filter(|key| valid_key(key)) else {
                return status_response(StatusCode::INTERNAL_SERVER_ERROR);
            };
            let Ok(mut link) = base.join("/activity/arkhub/pixel") else {
                return bad_request();
            };
            link.query_pairs_mut()
                .append_pair("id", &id.to_string())
                .append_pair("key", token);
            images.insert(
                id.to_string(),
                json!({"url": link.as_str(), "isBanned": false}),
            );
        }
    }
    let args = json!({"pixelArts": images});
    http(&ctx, now, "getPixelArt", args).await
}

pub(crate) async fn save_pixel_art(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let Some((json, data)) = upload_parts(ctx.content_type.as_str(), &body) else {
        return upload_failure(400);
    };
    let Ok(args) = contract::ActArkhubSavePixelArtRequest::parse(json) else {
        return upload_failure(400);
    };
    if args.brief["activityId"] != ARKHUB_ACTIVITY_ID {
        return upload_failure(400);
    }
    let Some(token) = args.brief["token"].as_str().filter(|text| text.len() == 32) else {
        return upload_failure(400);
    };
    let result = request(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ArkhubCommand::SavePixel {
            token: token.to_owned(),
            data: data.to_vec(),
        },
    )
    .await;
    match result {
        Some(Err(error)) if error.status == 400 => upload_failure(400),
        result => shard_reply(result, 200),
    }
}

async fn http(
    ctx: &PostContext<'_>,
    now: i64,
    action: &'static str,
    args: Value,
) -> PlayerResponse {
    shard_reply(
        request(
            &ctx.state,
            &ctx.uid,
            now,
            ArkhubCommand::Http { action, args },
        )
        .await,
        200,
    )
}

pub(crate) async fn refresh_invites(
    state: &ServerState,
    uid: &str,
    clock: Clock,
) -> Response<Full<Bytes>> {
    let command = ArkhubCommand::Http {
        action: "refreshHallInvites",
        args: json!({}),
    };
    shard_reply(
        request(state, uid, clock.server_time_seconds(), command).await,
        200,
    )
}

pub(crate) async fn send_invite(
    state: &ServerState,
    uid: &str,
    target: Option<&str>,
    clock: Clock,
) -> Response<Full<Bytes>> {
    let Some(target) = target.filter(|target| !target.is_empty() && *target != uid) else {
        return bad_request();
    };
    let denied = || json_status(StatusCode::OK, response::invite_send_body(3, EMPTY_DELTA));
    let Some(room) = state.arkhub().hall_room(uid) else {
        return denied();
    };
    if !state.social().read(|social| social.has_friend(uid, target)) {
        return denied();
    }
    let command = ArkhubCommand::Gateway {
        action: "receiveHallInvite",
        args: json!({"fromUid": uid, "roomId": room.id}),
    };
    let result = request(state, target, clock.server_time_seconds(), command).await;
    match result {
        Some(Ok(reply)) => {
            let result = dtnext_json::from_slice::<Value>(&reply.bytes)
                .ok()
                .and_then(|value| value["result"].as_i64())
                .unwrap_or(1);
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
    clock: Clock,
) -> Response<Full<Bytes>> {
    let (Some(from), Some(index)) = (args.from_uid, args.from_idx) else {
        return bad_request();
    };
    let accept = args.operate == Some(1);
    let room = if accept && state.social().read(|social| social.has_friend(uid, &from)) {
        state.arkhub().hall_room(&from).map(|room| room.id)
    } else {
        None
    };
    let command = ArkhubCommand::Http {
        action: "processHallInvite",
        args: json!({"fromUid": from, "index": index, "accept": accept, "roomId": room}),
    };
    shard_reply(
        request(state, uid, clock.server_time_seconds(), command).await,
        200,
    )
}

fn upload_parts<'a>(content_type: &str, body: &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let fields = crate::multipart::parts(content_type, body)?;
    let [(first, first_data), (second, second_data)] = fields.as_slice() else {
        return None;
    };
    match (*first, *second) {
        ("json", "pixelData") if second_data.len() == ARKHUB_PIXEL_BYTES => {
            Some((first_data, second_data))
        }
        ("pixelData", "json") if first_data.len() == ARKHUB_PIXEL_BYTES => {
            Some((second_data, first_data))
        }
        _ => None,
    }
}

fn upload_failure(status: i64) -> Response<Full<Bytes>> {
    json_status(
        StatusCode::OK,
        format!(
            r#"{{"statusCode":{status},"playerDataDelta":{{"modified":{{}},"deleted":{{}}}}}}"#
        )
        .into_bytes(),
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewItem {
    uid: String,
    pixel_art_id: u64,
    status: u64,
}

async fn review(state: &ServerState, now: i64, body: &[u8]) -> Response<Full<Bytes>> {
    let items = contract::ActArkhubReviewPixelArtRequest::parse(body).ok()
        .and_then(|args| serde_json::from_value::<Vec<ReviewItem>>(args.items).ok());
    let Some(items) = items.filter(|items| !items.is_empty() && items.len() <= PIXEL_LIMIT) else {
        return review_reply(StatusCode::BAD_REQUEST, "无效的画像审核批次");
    };
    let mut seen = std::collections::BTreeSet::new();
    for item in &items {
        if !matches!(item.status, 2 | 3) || item.pixel_art_id == 0
            || item.uid.is_empty() || item.uid.len() > 64 || item.uid.chars().any(char::is_control)
            || state.handle_for(&item.uid).id != arkhub_pixel_shard(item.pixel_art_id)
            || !seen.insert(item.pixel_art_id)
        {
            return review_reply(StatusCode::BAD_REQUEST, "无效或重复的画像审核条目");
        }
    }
    // 先核对全批所有者和状态；独立分片提交若遇故障，重复整个批次不会反复派发。
    for check_only in [true, false] {
        for item in &items {
            let out = request(state, &item.uid, now, ArkhubCommand::ReviewPixel {
                id: item.pixel_art_id, status: item.status, check_only,
            }).await;
            match out {
                Some(Ok(reply)) => {
                    if !check_only {
                        if let Ok(row) = dtnext_json::from_slice::<Value>(&reply.bytes) {
                            if row["changed"] == true {
                                super::pixel::notify_review(state, &item.uid, item.pixel_art_id, &row["image"]);
                            }
                        }
                    }
                }
                Some(Err(e)) if e.status == 400 => {
                    return review_reply(StatusCode::BAD_REQUEST, "找不到对应作者已提交的画像");
                }
                _ => return review_reply(StatusCode::SERVICE_UNAVAILABLE, "画像审核未全部提交，请重试"),
            }
        }
    }
    review_reply(StatusCode::OK, "")
}

fn review_reply(status: StatusCode, message: &str) -> Response<Full<Bytes>> {
    let message = serde_json::to_vec(message).expect("review message");
    json_status(status, response::arkhub_review_pixel_art_body(
        if status == StatusCode::OK { 0 } else { i64::from(status.as_u16()) },
        &message, EMPTY_DELTA,
    ))
}

fn valid_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) async fn pixel(
    state: &ServerState,
    id: u64,
    now: i64,
    public_only: bool,
) -> Result<Option<Value>, StatusCode> {
    read_pixel(state, id, now, public_only, false).await
}

async fn read_pixel(
    state: &ServerState, id: u64, now: i64, public_only: bool, metadata_only: bool,
) -> Result<Option<Value>, StatusCode> {
    let Some(shard) = state.shard_handle_at(arkhub_pixel_shard(id)) else {
        return Ok(None);
    };
    let result: ShardResult = send(shard, "", now, ArkhubCommand::Pixel { id, public_only, metadata_only })
        .await
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    match result {
        Ok(reply) => dtnext_json::from_slice(&reply.bytes)
            .map(Some)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR),
        Err(error) if error.status == 404 => Ok(None),
        Err(error) => {
            Err(StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        }
    }
}

pub(crate) async fn download(state: &ServerState, now: i64, query: &str) -> Response<Full<Bytes>> {
    let Some((id, key)) = query
        .strip_prefix("id=")
        .and_then(|query| query.split_once("&key="))
        .and_then(|(id, key)| Some((id.parse::<u64>().ok()?, key)))
    else {
        return bad_request();
    };
    if id == 0 || !valid_key(key) {
        return bad_request();
    }
    match pixel(state, id, now, false).await {
        Ok(Some(row)) if row["downloadKey"] == key && dtnext_rules::arkhub::pixel_status(&row) != 2 => {
            let Some(data) = row["data"]
                .as_str()
                .and_then(|text| STANDARD.decode(text).ok())
                .filter(|data| data.len() == ARKHUB_PIXEL_BYTES)
            else {
                return status_response(StatusCode::INTERNAL_SERVER_ERROR);
            };
            Response::builder()
                .status(StatusCode::OK)
                .header(hyper::header::CONTENT_TYPE, "application/octet-stream")
                .header(hyper::header::CACHE_CONTROL, "private, no-store")
                .header("X-Content-Type-Options", "nosniff")
                .body(Full::new(Bytes::from(data)))
                .expect("valid pixel response")
        }
        Ok(_) => status_response(StatusCode::NOT_FOUND),
        Err(status) => status_response(status),
    }
}

fn status_response(status: StatusCode) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .body(Full::new(Bytes::new()))
        .expect("valid pixel status")
}
