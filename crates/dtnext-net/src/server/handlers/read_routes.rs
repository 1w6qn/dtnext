use super::*;
use dtnext_contract::time_response;

pub(in crate::server) async fn dispatch_get(
    handler: Handler,
    state: &ServerState,
    clock: Clock,
    method: &Method,
    path: &str,
    query: &str,
) -> Response<Full<Bytes>> {
    let ts = clock.server_time_seconds();
    match handler {
        Handler::GalleryThumbnail => {
            let Some((uid, leaf_id, version)) = crate::gallery::query(query) else { return bad_request(); };
            let lookup_uid = uid.clone();
            let out = send_to_shard(state, &uid, |reply| ShardRequest::GalleryThumbnail { uid: lookup_uid, leaf_id, version, reply }).await;
            match out {
                Some(Ok(reply)) => match crate::gallery::decode_image(&reply.bytes) {
                    Some(bytes) => Response::builder().status(StatusCode::OK)
                        .header(hyper::header::CONTENT_TYPE, "image/jpeg")
                        .header(hyper::header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Full::new(Bytes::from(bytes))).expect("valid gallery image"),
                    None => not_found(method, path),
                },
                out => shard_reply(out, 200),
            }
        }
        Handler::ArkhubPixel => crate::arkhub::http_download(state, ts, query).await,
        Handler::ServerTime => json_ok(time_response::server_time_body(ts)),
        Handler::ServerTimeAuth => json_ok(time_response::server_time_body_auth(ts)),
        _ => not_found(method, path),
    }
}
