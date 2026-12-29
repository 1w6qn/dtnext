//! 形艺特辑的传输边界：V1 JSON、V2 multipart 与 JPEG；不在网络线程访问玩家状态。
use crate::server::bindings::PlayerResponse;
use crate::server::{bad_request, not_found, send_to_shard, shard_reply, GetContext, PostContext};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use dtnext_contract::query::GalleryThumbnailQuery;
use dtnext_contract::request;
use dtnext_shard::player_ops::gallery::{GalleryThumbnail, GalleryThumbnailUrls, GalleryUpdate};
use hyper::{Method, Response, StatusCode};
use serde_json::{Map, Value};

pub const BODY_LIMIT: usize = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;

fn is_multipart(content_type: &str) -> bool {
    content_type
        .get(.."multipart/form-data".len())
        .is_some_and(|value| value.eq_ignore_ascii_case("multipart/form-data"))
}

async fn json_update(ctx: PostContext<'_>, update: GalleryUpdate) -> PlayerResponse {
    if is_multipart(ctx.content_type()) {
        return bad_request();
    }
    ctx.player().execute(update).await
}

pub(crate) async fn get_first_rewards(
    ctx: PostContext<'_>,
    _: request::ArtMagazineGetFirstRewardsRequest,
) -> PlayerResponse {
    json_update(ctx, GalleryUpdate::FirstRewards).await
}

pub(crate) async fn change_magazine_squad(
    ctx: PostContext<'_>,
    req: request::ArtMagazineChangeMagazineSquadRequest,
) -> PlayerResponse {
    json_update(ctx, GalleryUpdate::ChangeSquad { squad: req.squad }).await
}

pub(crate) async fn get_collection_rewards(
    ctx: PostContext<'_>,
    req: request::ArtMagazineGetCollectionRewardsRequest,
) -> PlayerResponse {
    let update = GalleryUpdate::CollectionRewards {
        set_id: req.set_id,
        mission_id: req.mission_id,
    };
    json_update(ctx, update).await
}

pub(crate) async fn get_thumbnail_url(
    ctx: PostContext<'_>,
    req: request::ArtMagazineGetThumbnailUrlRequest,
) -> PlayerResponse {
    let Some(origin) = ctx.origin() else {
        return bad_request();
    };
    if is_multipart(ctx.content_type()) {
        return bad_request();
    }
    let urls = GalleryThumbnailUrls {
        id_list: req.id_list,
        origin,
    };
    ctx.player().execute(urls).await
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
        .body(Bytes::from(bytes))
        .expect("valid gallery image")
}

pub(crate) async fn save_diy_magazine_v1(
    ctx: PostContext<'_>,
    req: request::ArtMagazineSaveDiyMagazineV1Request,
) -> PlayerResponse {
    if is_multipart(ctx.content_type()) {
        return bad_request();
    }
    let Some(thumbnail) = json_thumbnail(&req.thumbnail) else {
        return bad_request();
    };
    let update = GalleryUpdate::SaveMagazine { magazine: req.magazine, thumbnail };
    ctx.player().execute(update).await
}

pub(crate) async fn save_diy_magazine_v2(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    let content_type = ctx.content_type();
    let data = if is_multipart(content_type) {
        multipart_magazine(content_type, &body)
    } else {
        MagazineForm::from_json(&body).map(|form| (form, None))
    };
    let Some((form, mut thumbnail)) = data else {
        return bad_request();
    };
    if let Some(image) = form.thumbnail {
        if thumbnail.is_some() {
            return bad_request();
        }
        let Some(parsed) = image.as_str().and_then(json_thumbnail) else {
            return bad_request();
        };
        thumbnail = parsed;
    }
    let update = GalleryUpdate::SaveMagazine { magazine: form.magazine, thumbnail };
    ctx.player().execute(update).await
}

struct MagazineForm {
    magazine: Value,
    // V2 可省略 JSON 图片；显式 null 是非法图片，有该键时也不能同时上传 JPEG 部件。
    thumbnail: Option<Value>,
}

impl MagazineForm {
    fn from_json(body: &[u8]) -> Option<Self> {
        let mut fields: Map<String, Value> = dtnext_json::from_slice(body).ok()?;
        Some(Self {
            magazine: fields.remove("magazine").unwrap_or(Value::Null),
            thumbnail: fields.remove("thumbnail"),
        })
    }
}

fn multipart_magazine(
    content_type: &str,
    body: &[u8],
) -> Option<(MagazineForm, Option<String>)> {
    let mut form = None;
    let mut thumbnail = None;
    for (name, data) in crate::server::multipart::parts(content_type, body)? {
        match name {
            "json" if form.is_none() => form = Some(MagazineForm::from_json(data)?),
            "magazine" if form.is_none() => {
                form = Some(MagazineForm {
                    magazine: dtnext_json::from_slice(data).ok()?,
                    thumbnail: None,
                });
            }
            "thumbnail" | "thumbnail.jpg" if thumbnail.is_none() && jpeg(data) => {
                thumbnail = Some(STANDARD.encode(data));
            }
            _ => return None,
        }
    }
    Some((form?, thumbnail))
}

fn json_thumbnail(text: &str) -> Option<Option<String>> {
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
