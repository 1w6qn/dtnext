//! 形艺特辑的传输边界：V1 JSON、V2 multipart 与 JPEG；不在网络线程访问玩家状态。
use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use dtnext_shard::player_ops::gallery::GalleryCommand;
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

pub fn decode_image(text: &[u8]) -> Option<Vec<u8>> {
    if text.len() > IMAGE_LIMIT.div_ceil(3) * 4 {
        return None;
    }
    let data = STANDARD.decode(text).ok()?;
    jpeg(&data).then_some(data)
}

pub fn query(query: &str) -> Option<(String, String, i64)> {
    let mut fields = Map::new();
    for part in query.split('&') {
        let (key, value) = part.split_once('=')?;
        let decoded = unescape(value)?;
        if fields
            .insert(key.to_string(), Value::String(decoded))
            .is_some()
        {
            return None;
        }
    }
    if fields.len() != 3 {
        return None;
    }
    Some((
        fields.get("uid")?.as_str()?.to_string(),
        fields.get("leafId")?.as_str()?.to_string(),
        fields.get("version")?.as_str()?.parse().ok()?,
    ))
}

fn unescape(value: &str) -> Option<String> {
    if value.len() > 512 {
        return None;
    }
    let mut bytes = Vec::new();
    let mut input = value.bytes();
    while let Some(b) = input.next() {
        bytes.push(if b == b'%' {
            let hi = (input.next()? as char).to_digit(16)?;
            let lo = (input.next()? as char).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    String::from_utf8(bytes).ok()
}
