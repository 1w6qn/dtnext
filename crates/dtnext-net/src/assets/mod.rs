//! Client bootstrap and immutable CDN objects; binaries never enter the game JSON path.
mod cache;
pub mod history;
mod index;

use bytes::Bytes;
use http::{header as h, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full, StreamBody};
use hyper::body::Frame;
pub use index::Distribution;
use index::Object;
use std::io;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

pub(crate) type AssetBody = UnsyncBoxBody<Bytes, io::Error>;

pub(crate) fn full(bytes: Bytes) -> AssetBody {
    Full::new(bytes)
        .map_err(|never| match never {})
        .boxed_unsync()
}

fn error(status: StatusCode) -> Response<AssetBody> {
    let mut r = Response::new(full(Bytes::new()));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(h::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn bytes_response(bytes: &Bytes, head: bool, immutable: bool) -> Response<AssetBody> {
    Response::builder()
        .header(h::CONTENT_LENGTH, bytes.len())
        .header(h::CONTENT_TYPE, "application/json")
        .header(
            h::CACHE_CONTROL,
            if immutable {
                "public, max-age=31536000, immutable"
            } else {
                "no-store"
            },
        )
        .body(full(if head { Bytes::new() } else { bytes.clone() }))
        .expect("static asset headers")
}

/// Turn a URL segment into a lookup key, not a filesystem path. Encoded
/// separators, double escapes and Windows alternate streams cannot match.
fn filename(raw: &str) -> Option<String> {
    if raw.len() > 768 {
        return None;
    }
    let mut out = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        let b = if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            ((hi << 4) | lo) as u8
        } else {
            b
        };
        if !b.is_ascii_alphanumeric() && !b"_-.[+]()@ '".contains(&b) {
            return None;
        }
        out.push(b);
    }
    String::from_utf8(out).ok()
}

impl Distribution {
    pub(crate) async fn route<B>(&self, req: &Request<B>) -> Option<Response<AssetBody>> {
        let path = req.uri().path();
        let platform_prefix = "/assetbundle/official/";
        let legacy_prefix = "/config/prod/official/";
        let is_config = matches!(
            path,
            "/config/prod/official/network_config" | "/config/prod/official/network_config/"
        );
        if !is_config && !path.starts_with(platform_prefix) && !path.starts_with(legacy_prefix) {
            return None;
        }
        if is_config && self.network_config.is_none() {
            return None;
        }
        let head = req.method() == Method::HEAD;
        if !head && req.method() != Method::GET {
            let mut r = error(StatusCode::METHOD_NOT_ALLOWED);
            r.headers_mut()
                .insert(h::ALLOW, HeaderValue::from_static("GET, HEAD"));
            return Some(r);
        }
        if is_config {
            return self
                .network_config
                .as_ref()
                .map(|body| bytes_response(body, head, false));
        }
        let rest = path
            .strip_prefix(platform_prefix)
            .or_else(|| path.strip_prefix(legacy_prefix))?;
        let (platform, tail) = rest.split_once('/')?;
        if platform != self.platform {
            return Some(error(StatusCode::NOT_FOUND));
        }
        if tail == "version" {
            return Some(bytes_response(&self.version, head, false));
        }
        if !path.starts_with(platform_prefix) {
            return None;
        }
        let found = tail
            .strip_prefix("assets/")
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(version, name)| self.releases.get(version).zip(filename(name)));
        let Some((release, name)) = found else {
            return Some(error(StatusCode::NOT_FOUND));
        };
        if name == "hot_update_list.json" {
            return Some(bytes_response(&release.bytes, head, true));
        }
        let Some(object) = release.files.get(&name) else {
            return Some(error(StatusCode::NOT_FOUND));
        };
        if let Some(root) = &object.local {
            let requested = root.join(&name);
            match tokio::fs::canonicalize(&requested).await {
                Ok(path) if path.starts_with(root.as_ref()) => {
                    return Some(serve_local(path, object.bytes, req.headers(), head).await);
                }
                Ok(_) => return Some(error(StatusCode::FORBIDDEN)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!(error=%e, asset=%name, "local asset lookup failed");
                    return Some(error(StatusCode::BAD_GATEWAY));
                }
            }
        }
        if let Some(cache) = &self.history_cache {
            match cache.get(self, &name, object, head).await {
                Ok(Some(path)) => return Some(serve_local(path, object.bytes, req.headers(), head).await),
                Ok(None) => {}
                Err(cache::FetchError::Missing) => return Some(error(StatusCode::NOT_FOUND)),
                Err(cache::FetchError::Other(err)) => {
                    tracing::warn!(error=%err, asset=%name, "historical asset fill failed");
                    return Some(error(StatusCode::BAD_GATEWAY));
                }
            }
        }
        Some(self.serve_remote(&name, object, req.headers(), head).await)
    }

    async fn serve_remote(
        &self,
        name: &str,
        object: &Object,
        headers: &HeaderMap,
        head: bool,
    ) -> Response<AssetBody> {
        let url = index::asset_url(self.cdn, self.platform, &object.upstream, name);
        let method = if head { Method::HEAD } else { Method::GET };
        let mut request = self
            .client
            .request(method, url)
            .header(h::ACCEPT_ENCODING, "identity");
        for header in [
            h::RANGE,
            h::IF_RANGE,
            h::IF_NONE_MATCH,
            h::IF_MODIFIED_SINCE,
        ] {
            if let Some(value) = headers.get(&header) {
                if value.len() > 4096 {
                    return error(StatusCode::BAD_REQUEST);
                }
                request = request.header(header, value.clone());
            }
        }
        let remote = match request.send().await {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(error=%err, asset=%name, "asset CDN request failed");
                return error(StatusCode::BAD_GATEWAY);
            }
        };
        let status = remote.status();
        let rh = remote.headers();
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE) {
            return error(StatusCode::NOT_FOUND);
        }
        let length = rh
            .get(h::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        let range = rh.get(h::CONTENT_RANGE).and_then(|v| v.to_str().ok());
        let encoding = rh.get(h::CONTENT_ENCODING).and_then(|v| v.to_str().ok());
        if encoding.is_some_and(|v| !v.eq_ignore_ascii_case("identity")) {
            return error(StatusCode::BAD_GATEWAY);
        }
        let payload_len = match status {
            StatusCode::OK if length == Some(object.bytes) => object.bytes,
            StatusCode::PARTIAL_CONTENT if headers.contains_key(h::RANGE) => {
                match range.and_then(parse_content_range) {
                    Some((a, b, total))
                        if total == object.bytes
                            && a <= b
                            && b < total
                            && length == Some(b - a + 1) =>
                    {
                        b - a + 1
                    }
                    _ => return error(StatusCode::BAD_GATEWAY),
                }
            }
            StatusCode::RANGE_NOT_SATISFIABLE if headers.contains_key(h::RANGE) => {
                return unsatisfiable(object.bytes)
            }
            StatusCode::NOT_MODIFIED
                if headers.contains_key(h::IF_NONE_MATCH)
                    || headers.contains_key(h::IF_MODIFIED_SINCE) =>
            {
                0
            }
            _ => {
                tracing::warn!(%status, asset=%name, version=%object.upstream,
                    expected_bytes=object.bytes, actual_bytes=?length, "unexpected asset CDN response");
                return error(StatusCode::BAD_GATEWAY);
            }
        };
        let mut out = Response::builder()
            .status(status)
            .header(h::ACCEPT_RANGES, "bytes")
            .header(h::CACHE_CONTROL, "public, max-age=31536000, immutable");
        if status != StatusCode::NOT_MODIFIED {
            out = out
                .header(h::CONTENT_TYPE, "application/octet-stream")
                .header(h::CONTENT_LENGTH, payload_len);
        }
        for name in [h::ETAG, h::LAST_MODIFIED, h::CONTENT_RANGE] {
            if let Some(v) = rh.get(&name) {
                out = out.header(name, v);
            }
        }
        let body = if head || payload_len == 0 {
            full(Bytes::new())
        } else {
            let stream =
                futures_util::stream::unfold(Some((remote, payload_len)), |state| async move {
                    let (mut response, remaining) = state?;
                    if remaining == 0 {
                        return None;
                    }
                    match response.chunk().await {
                        Ok(Some(bytes)) if (bytes.len() as u64) <= remaining => {
                            let left = remaining - bytes.len() as u64;
                            Some((Ok(Frame::data(bytes)), Some((response, left))))
                        }
                        Ok(_) => Some((
                            Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "invalid asset response length",
                            )),
                            None,
                        )),
                        Err(e) => Some((Err(io::Error::other(e)), None)),
                    }
                });
            StreamBody::new(stream).boxed_unsync()
        };
        out.body(body).expect("validated asset headers")
    }
}

fn parse_content_range(s: &str) -> Option<(u64, u64, u64)> {
    let (range, total) = s.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?, total.parse().ok()?))
}

fn requested_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    if start.is_empty() {
        let suffix: u64 = end.parse().ok()?;
        return (suffix != 0 && len != 0).then(|| (len.saturating_sub(suffix), len - 1));
    }
    let start: u64 = start.parse().ok()?;
    let end = if end.is_empty() {
        len.checked_sub(1)?
    } else {
        end.parse::<u64>().ok()?.min(len.checked_sub(1)?)
    };
    (start <= end).then_some((start, end))
}

fn unsatisfiable(len: u64) -> Response<AssetBody> {
    let mut r = error(StatusCode::RANGE_NOT_SATISFIABLE);
    r.headers_mut().insert(
        h::CONTENT_RANGE,
        HeaderValue::from_str(&format!("bytes */{len}")).expect("range header"),
    );
    r.headers_mut()
        .insert(h::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    r
}

async fn serve_local(
    path: std::path::PathBuf,
    expected: u64,
    headers: &HeaderMap,
    head: bool,
) -> Response<AssetBody> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(_) => return error(StatusCode::BAD_GATEWAY),
    };
    let Ok(metadata) = file.metadata().await else {
        return error(StatusCode::BAD_GATEWAY);
    };
    if !metadata.is_file() || metadata.len() != expected {
        return error(StatusCode::BAD_GATEWAY);
    }
    let mut out = Response::builder()
        .header(h::ACCEPT_RANGES, "bytes")
        .header(h::CONTENT_TYPE, "application/octet-stream")
        .header(h::CACHE_CONTROL, "public, max-age=31536000, immutable");
    // There is no strong local validator: If-Range therefore falls back to a complete body.
    let mut len = expected;
    if let Some(range) = headers
        .get(h::RANGE)
        .filter(|_| !headers.contains_key(h::IF_RANGE))
    {
        let Some((a, b)) = range
            .to_str()
            .ok()
            .and_then(|s| requested_range(s, expected))
        else {
            return unsatisfiable(expected);
        };
        len = b - a + 1;
        out = out
            .status(StatusCode::PARTIAL_CONTENT)
            .header(h::CONTENT_RANGE, format!("bytes {a}-{b}/{expected}"));
        if !head && file.seek(io::SeekFrom::Start(a)).await.is_err() {
            return error(StatusCode::BAD_GATEWAY);
        }
    }
    let body = if head {
        full(Bytes::new())
    } else {
        let stream = futures_util::stream::unfold(Some((file, len)), |state| async move {
            let (mut file, left) = state?;
            if left == 0 {
                return None;
            }
            let mut buf = vec![0; left.min(64 * 1024) as usize];
            match file.read(&mut buf).await {
                Ok(0) => Some((
                    Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "asset file truncated",
                    )),
                    None,
                )),
                Ok(n) => {
                    buf.truncate(n);
                    Some((
                        Ok(Frame::data(Bytes::from(buf))),
                        Some((file, left - n as u64)),
                    ))
                }
                Err(e) => Some((Err(e), None)),
            }
        });
        StreamBody::new(stream).boxed_unsync()
    };
    out.header(h::CONTENT_LENGTH, len)
        .body(body)
        .expect("validated local headers")
}
