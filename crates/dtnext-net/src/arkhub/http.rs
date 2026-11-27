use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use dtnext_contract::{encode::EMPTY_DELTA, request as contract, response, Handler};
use dtnext_core::Clock;
use dtnext_shard::{
    arkhub_pixel_shard, ArkhubCommand, ShardResult, ARKHUB_ACTIVITY_ID, ARKHUB_PIXEL_BYTES,
};
use http_body_util::Full;
use hyper::{Response, StatusCode};
use serde_json::{json, Map, Value};

use super::{request, send};
use crate::server::{bad_request, json_status, service_unavailable, shard_reply};
use crate::ServerState;

pub(crate) const BODY_LIMIT: usize = 32 * 1024;
const PIXEL_LIMIT: usize = 100;

pub(crate) struct Request<'a> {
    pub state: &'a ServerState,
    pub uid: &'a str,
    pub body: &'a [u8],
    pub content_type: &'a str,
    pub origin: &'a str,
    pub host: &'a str,
    pub clock: Clock,
}

pub(crate) async fn dispatch(handler: Handler, context: Request<'_>) -> Response<Full<Bytes>> {
    let Request {
        state,
        uid,
        body,
        content_type,
        origin,
        host,
        clock,
    } = context;
    let now = clock.server_time_seconds();
    macro_rules! parse {
        ($name:ident, $body:expr) => {
            match contract::$name::parse($body) {
                Ok(value) => value,
                Err(_) => return bad_request(),
            }
        };
    }
    macro_rules! activity {
        ($id:expr) => {
            if $id != ARKHUB_ACTIVITY_ID {
                return bad_request();
            }
        };
    }
    let (action, args) = match handler {
        Handler::ArkhubEnterHall => {
            let args = parse!(ActArkhubEnterHallRequest, body);
            activity!(args.activity_id);
            let Some((endpoint, port)) = state.arkhub().address(host) else {
                return service_unavailable();
            };
            ("enterHall", json!({"endpoint": endpoint, "port": port}))
        }
        Handler::ArkhubSyncInfo => {
            let args = parse!(ActArkhubSyncInfoRequest, body);
            activity!(args.activity_id);
            let Some((endpoint, port)) = state.arkhub().address(host) else {
                return service_unavailable();
            };
            ("syncInfo", json!({"endpoint": endpoint, "port": port}))
        }
        Handler::ArkhubGetFriendUidList => {
            let args = parse!(ActArkhubGetFriendUidListRequest, body);
            activity!(args.activity_id);
            (
                "getFriendUidList",
                json!({"friendUidList": state.social().read(|social| social.friend_ids(uid))}),
            )
        }
        Handler::ArkhubSetSecretary => {
            let args = parse!(ActArkhubSetSecretaryRequest, body);
            activity!(args.activity_id);
            (
                "setSecretary",
                json!({"secretary": args.secretary, "secretarySkinId": args.secretary_skin_id, "secretarySkinSp": args.secretary_skin_sp.unwrap_or_default()}),
            )
        }
        Handler::ArkhubSetSquad => {
            let args = parse!(ActArkhubSetSquadRequest, body);
            activity!(args.activity_id);
            (
                "setSquad",
                json!({"index": args.index.unwrap_or(0), "slots": args.slots}),
            )
        }
        Handler::ArkhubReviewPixelArt => {
            let args = parse!(ActArkhubReviewPixelArtRequest, body);
            ("reviewPixelArt", json!({"items": args.items}))
        }
        Handler::ArkhubReport => {
            let args = parse!(ActivityReportPlayerRequest, body);
            activity!(args.activity_id);
            if args.uid == uid {
                return bad_request();
            }
            ("report", json!({"uid": args.uid, "reasons": args.reasons}))
        }
        Handler::ArkhubGetPixelArt => {
            let args = parse!(ActArkhubGetPixelArtRequest, body);
            activity!(args.activity_id);
            if args.pixel_art_ids.len() > PIXEL_LIMIT
                || args.pixel_art_ids.iter().any(|&id| id <= 0)
            {
                return bad_request();
            }
            let mut images = Map::new();
            for id in args.pixel_art_ids {
                let key = id.to_string();
                if images.contains_key(&key) {
                    continue;
                }
                let row = match pixel(state, id as u64, now, false).await {
                    Ok(row) => row,
                    Err(status) => return status_response(status),
                };
                let Some(row) = row else { continue };
                if row["uid"] == uid || row["published"] == true {
                    let Some(token) = row["downloadKey"].as_str() else {
                        continue;
                    };
                    let url = format!("{origin}/activity/arkhub/pixel?id={id}&key={token}");
                    images.insert(key, json!({"url": url, "isBanned": false}));
                }
            }
            ("getPixelArt", json!({"pixelArts": images}))
        }
        Handler::ArkhubSavePixelArt => {
            let Some((json, data)) = upload_parts(content_type, body) else {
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
                state,
                uid,
                now,
                ArkhubCommand::SavePixel {
                    token: token.to_owned(),
                    data: data.to_vec(),
                },
            )
            .await;
            return match result {
                Some(Err(error)) if error.status == 400 => upload_failure(400),
                result => shard_reply(result, 200),
            };
        }
        _ => return status_response(StatusCode::NOT_FOUND),
    };
    shard_reply(
        request(state, uid, now, ArkhubCommand::Http { action, args }).await,
        200,
    )
}

pub(crate) fn is_hall_invite(kind: Option<&str>, id: Option<&str>) -> bool {
    matches!(kind, Some("ACTIVITY" | "0")) && id == Some(ARKHUB_ACTIVITY_ID)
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
            let result = serde_json::from_slice::<Value>(&reply.bytes)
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

pub(super) async fn pixel(
    state: &ServerState,
    id: u64,
    now: i64,
    public_only: bool,
) -> Result<Option<Value>, StatusCode> {
    let Some(shard) = state.shard_handle_at(arkhub_pixel_shard(id)) else {
        return Ok(None);
    };
    let result: ShardResult = send(shard, "", now, ArkhubCommand::Pixel { id, public_only })
        .await
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    match result {
        Ok(reply) => serde_json::from_slice(&reply.bytes)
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
    if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return bad_request();
    }
    match pixel(state, id, now, false).await {
        Ok(Some(row)) if row["downloadKey"] == key => {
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
                .header(hyper::header::CACHE_CONTROL, "private, no-cache")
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
