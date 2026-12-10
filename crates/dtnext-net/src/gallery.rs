//! 形艺特辑的传输边界：V1 JSON、V2 multipart 与 JPEG；不在网络线程访问玩家状态。
use crate::bindings::PlayerResponse;
use crate::server::{bad_request, not_found, send_to_shard, shard_reply, GetContext, PostContext};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use dtnext_contract::query::GalleryThumbnailQuery;
use dtnext_shard::player_ops::gallery::{GalleryCommand, GalleryThumbnail};
use http_body_util::Full;
use hyper::{Method, Response, StatusCode};
use serde_json::{Map, Value};

pub const BODY_LIMIT: usize = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;

fn is_multipart(content_type: &str) -> bool {
    content_type
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
}

async fn command(
    ctx: PostContext<'_>,
    action: &str,
    args: Value,
    thumbnail: Option<String>,
) -> PlayerResponse {
    ctx.player()
        .execute(GalleryCommand {
            action: action.to_owned(),
            args,
            thumbnail,
            origin: ctx.origin.clone(),
        })
        .await
}

async fn json_command(ctx: PostContext<'_>, action: &str, args: Value) -> PlayerResponse {
    if is_multipart(&ctx.content_type) {
        return bad_request();
    }
    command(ctx, action, args, None).await
}

pub(crate) async fn get_first_rewards(ctx: PostContext<'_>, args: Value) -> PlayerResponse {
    json_command(ctx, "getFirstRewards", args).await
}

pub(crate) async fn change_magazine_squad(ctx: PostContext<'_>, args: Value) -> PlayerResponse {
    json_command(ctx, "changeMagazineSquad", args).await
}

pub(crate) async fn get_collection_rewards(ctx: PostContext<'_>, args: Value) -> PlayerResponse {
    json_command(ctx, "getCollectionRewards", args).await
}

pub(crate) async fn get_thumbnail_url(ctx: PostContext<'_>, args: Value) -> PlayerResponse {
    if ctx.origin.is_empty() {
        return bad_request();
    }
    json_command(ctx, "getThumbnailUrl", args).await
}

pub(crate) async fn thumbnail(ctx: GetContext<'_>, query: GalleryThumbnailQuery) -> PlayerResponse {
    let GalleryThumbnailQuery { uid, leaf_id, version } = query;
    let result = send_to_shard(ctx.state, &uid, ctx.now, GalleryThumbnail { leaf_id, version }).await;
    let Some(Ok(reply)) = result else {
        return shard_reply(result, ctx.endpoint.status);
    };
    let Some(bytes) = decode_image(&reply.bytes) else {
        return not_found(&Method::GET, ctx.endpoint.path);
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(hyper::header::CONTENT_TYPE, "image/jpeg")
        .header(hyper::header::CACHE_CONTROL, "public, max-age=31536000, immutable")
        .header("X-Content-Type-Options", "nosniff")
        .body(Full::new(Bytes::from(bytes)))
        .expect("valid gallery image")
}

pub(crate) async fn save_diy_magazine_v1(ctx: PostContext<'_>, mut args: Value) -> PlayerResponse {
    if is_multipart(&ctx.content_type) {
        return bad_request();
    }
    let Some(image) = args
        .as_object_mut()
        .and_then(|object| object.remove("thumbnail"))
    else {
        return bad_request();
    };
    let Some(thumbnail) = json_thumbnail(image) else {
        return bad_request();
    };
    command(ctx, "saveDiyMagazineV1", args, thumbnail).await
}

pub(crate) async fn save_diy_magazine_v2(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    let data = if is_multipart(&ctx.content_type) {
        multipart_magazine(&ctx.content_type, &body)
    } else {
        dtnext_json::from_slice::<Map<String, Value>>(&body)
            .ok()
            .map(|args| (args, None))
    };
    let Some((mut args, mut thumbnail)) = data else {
        return bad_request();
    };
    if let Some(image) = args.remove("thumbnail") {
        if thumbnail.is_some() {
            return bad_request();
        }
        let Some(parsed) = json_thumbnail(image) else {
            return bad_request();
        };
        thumbnail = parsed;
    }
    command(ctx, "saveDiyMagazineV2", Value::Object(args), thumbnail).await
}

fn multipart_magazine(
    content_type: &str,
    body: &[u8],
) -> Option<(Map<String, Value>, Option<String>)> {
    let mut args = None;
    let mut thumbnail = None;
    for (name, data) in crate::multipart::parts(content_type, body)? {
        match name {
            "json" if args.is_none() => args = Some(dtnext_json::from_slice(data).ok()?),
            "magazine" if args.is_none() => {
                let magazine = dtnext_json::from_slice(data).ok()?;
                args = Some(Map::from_iter([("magazine".to_owned(), magazine)]));
            }
            "thumbnail" | "thumbnail.jpg" if thumbnail.is_none() && jpeg(data) => {
                thumbnail = Some(STANDARD.encode(data));
            }
            _ => return None,
        }
    }
    Some((args?, thumbnail))
}

fn json_thumbnail(image: Value) -> Option<Option<String>> {
    let text = image.as_str()?;
    if text.is_empty() {
        return Some(None);
    }
    let text = text.strip_prefix("data:image/jpeg;base64,").unwrap_or(text);
    let bytes = STANDARD.decode(text).ok()?;
    jpeg(&bytes).then(|| Some(STANDARD.encode(bytes)))
}

fn jpeg(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && bytes.len() <= IMAGE_LIMIT
        && bytes.starts_with(&[0xff, 0xd8])
        && bytes.ends_with(&[0xff, 0xd9])
}

fn decode_image(text: &[u8]) -> Option<Vec<u8>> {
    if text.len() > IMAGE_LIMIT.div_ceil(3) * 4 {
        return None;
    }
    let data = STANDARD.decode(text).ok()?;
    jpeg(&data).then_some(data)
}
