use super::*;
use dtnext_shard::player_ops::gallery::GalleryThumbnail;
use dtnext_contract::{time_response, ReadRoute};

pub(in crate::server) async fn dispatch(
    route: ReadRoute,
    state: &ServerState,
    clock: Clock,
    path: &str,
    query: &str,
) -> Response<Full<Bytes>> {
    let ts = clock.server_time_seconds();
    match route {
        ReadRoute::GalleryThumbnail => {
            let Some((uid, leaf_id, version)) = crate::gallery::query(query) else { return bad_request(); };
            let out = send_to_shard(state, &uid, ts, GalleryThumbnail { leaf_id, version }).await;
            match out {
                Some(Ok(reply)) => match crate::gallery::decode_image(&reply.bytes) {
                    Some(bytes) => Response::builder().status(StatusCode::OK)
                        .header(hyper::header::CONTENT_TYPE, "image/jpeg")
                        .header(hyper::header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Full::new(Bytes::from(bytes))).expect("valid gallery image"),
                    None => not_found(&Method::GET, path),
                },
                out => shard_reply(out, 200),
            }
        }
        ReadRoute::ArkhubPixel => crate::arkhub::http_download(state, ts, query).await,
        ReadRoute::ServerTime => json_ok(time_response::server_time_body(ts)),
        ReadRoute::ServerTimeAuth => json_ok(time_response::server_time_body_auth(ts)),
    }
}
