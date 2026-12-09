use super::*;
use dtnext_contract::time_response;

pub(in crate::server) enum ReadRoute {
    ServerTime,
    ServerTimeAuth,
    GalleryThumbnail,
    ArkhubPixel,
}

impl ReadRoute {
    pub(in crate::server) async fn dispatch(
        self,
        state: &ServerState,
        clock: Clock,
        path: &str,
        query: &str,
    ) -> Response<Full<Bytes>> {
        let ts = clock.server_time_seconds();
        match self {
            Self::GalleryThumbnail => {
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
                        None => not_found(&Method::GET, path),
                    },
                    out => shard_reply(out, 200),
                }
            }
            Self::ArkhubPixel => crate::arkhub::http_download(state, ts, query).await,
            Self::ServerTime => json_ok(time_response::server_time_body(ts)),
            Self::ServerTimeAuth => json_ok(time_response::server_time_body_auth(ts)),
        }
    }
}
