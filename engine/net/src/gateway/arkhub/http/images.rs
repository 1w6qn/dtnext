use super::*;
use crate::gateway::arkhub::send;
use crate::server::GetContext;
use base64::{engine::general_purpose::STANDARD, Engine};
use dtnext_contract::{
    encode::{self, Part},
    query::ArkhubDownloadQuery,
};
use dtnext_shard::{arkhub_pixel_shard, ShardResult, ARKHUB_PIXEL_BYTES};
use serde_json::Map;
use std::collections::BTreeSet;

pub(crate) async fn get_pixel_art(
    ctx: PostContext<'_>,
    args: contract::ActArkhubGetPixelArtRequest,
) -> PlayerResponse {
    let now = ctx.now;
    let state = ctx.state;
    if args.activity_id != ARKHUB_ACTIVITY_ID {
        return bad_request();
    }
    let Ok(ids) = serde_json::from_value::<Vec<u64>>(args.pixel_art_ids) else {
        return bad_request();
    };
    if ids.len() > PIXEL_LIMIT || ids.contains(&0) {
        return bad_request();
    }

    let Some(base) = public_origin(&ctx) else {
        return bad_request();
    };
    let mut images = Map::new();
    for id in ids.into_iter().collect::<BTreeSet<_>>() {
        let row = match read_pixel(state, id, now, false, true).await {
            Ok(row) => row,
            Err(status) => return status_response(status),
        };
        let Some(row) = row else { continue };

        match image_metadata(&base, ctx.uid.as_str(), id, &row) {
            Ok(Some(metadata)) => {
                images.insert(id.to_string(), metadata);
            }
            Ok(None) => {}
            Err(error) => return error,
        }
    }
    let args = json!({"pixelArts": images});
    http(&ctx, "getPixelArt", args).await
}

fn public_origin(ctx: &PostContext<'_>) -> Option<url::Url> {
    let base = ctx
        .state
        .arkhub_pixel_public_origin
        .clone()
        .map_or_else(|| url::Url::parse(&ctx.origin().unwrap_or_default()), Ok)
        .ok()?;
    (matches!(base.scheme(), "http" | "https")
        && base.username().is_empty()
        && base.password().is_none()
        && base.host().is_some())
    .then_some(base)
}

fn image_metadata(
    base: &url::Url,
    uid: &str,
    id: u64,
    row: &Value,
) -> Result<Option<Value>, PlayerResponse> {
    let owner = row["uid"] == uid;
    if dtnext_rules::arkhub::pixel_status(row) == 2 {
        return Ok((owner || row["wasPublic"] == true).then(|| json!({"url":"", "isBanned": true})));
    }
    if !owner && !dtnext_rules::arkhub::pixel_public(row) {
        return Ok(None);
    }
    let token = row["downloadKey"]
        .as_str()
        .filter(|key| ArkhubDownloadQuery::valid_key(key))
        .ok_or_else(|| status_response(StatusCode::INTERNAL_SERVER_ERROR))?;
    let mut link = base
        .join("/activity/arkhub/pixel")
        .map_err(|_| bad_request())?;
    link.query_pairs_mut()
        .append_pair("id", &id.to_string())
        .append_pair("key", token);

    Ok(Some(json!({"url":link.as_str(),"isBanned":false})))
}

pub(crate) async fn save_pixel_art(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    let now = ctx.now;
    let Some((json, data)) = upload_parts(ctx.content_type(), &body) else {
        return upload_failure();
    };
    let Ok(args) = contract::ActArkhubSavePixelArtRequest::parse(json) else {
        return upload_failure();
    };
    if args.brief["activityId"] != ARKHUB_ACTIVITY_ID {
        return upload_failure();
    }
    let Some(token) = args.brief["token"].as_str().filter(|text| text.len() == 32) else {
        return upload_failure();
    };
    let result = request(
        ctx.state,
        ctx.uid.as_str(),
        now,
        ArkhubCommand::SavePixel {
            token: token.to_owned(),
            data: data.to_vec(),
        },
    )
    .await;
    match result {
        Some(Err(error)) if error.status == 400 => upload_failure(),
        result => shard_reply(result, 200),
    }
}

fn upload_parts<'a>(content_type: &str, body: &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let fields = crate::server::multipart::parts(content_type, body)?;
    let (json, data) = match fields.as_slice() {
        [("json", json), ("pixelData", data)] | [("pixelData", data), ("json", json)] => {
            (*json, *data)
        }
        _ => return None,
    };
    (data.len() == ARKHUB_PIXEL_BYTES).then_some((json, data))
}

fn upload_failure() -> PlayerResponse {
    json_status(
        StatusCode::OK,
        encode::body(&[
            ("statusCode", Part::I64(400)),
            ("playerDataDelta", Part::Delta(EMPTY_DELTA)),
        ]),
    )
}

pub(in super::super) async fn pixel(
    state: &ServerState,
    id: u64,
    now: i64,
    public_only: bool,
) -> Result<Option<Value>, StatusCode> {
    read_pixel(state, id, now, public_only, false).await
}

async fn read_pixel(
    state: &ServerState,
    id: u64,
    now: i64,
    public_only: bool,
    metadata_only: bool,
) -> Result<Option<Value>, StatusCode> {
    let Some(shard) = state.router.handle_at(arkhub_pixel_shard(id)) else {
        return Ok(None);
    };
    let result: ShardResult = send(
        shard,
        "",
        now,
        ArkhubCommand::Pixel {
            id,
            public_only,
            metadata_only,
        },
    )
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

pub(crate) async fn download(ctx: GetContext<'_>, query: ArkhubDownloadQuery) -> PlayerResponse {
    match pixel(ctx.state, query.id.get(), ctx.now, false).await {
        Ok(Some(row))
            if row["downloadKey"] == query.key.as_str()
                && dtnext_rules::arkhub::pixel_status(&row) != 2 =>
        {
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
                .body(Bytes::from(data))
                .expect("valid pixel response")
        }
        Ok(_) => status_response(StatusCode::NOT_FOUND),
        Err(status) => status_response(status),
    }
}
