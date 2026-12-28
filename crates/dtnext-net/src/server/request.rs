use std::sync::OnceLock;
use std::time::{Duration, Instant};

use bytes::Bytes;
use dtnext_config::clock::Clock;
use dtnext_contract::handler::{Account, Arkhub, Multiplay, Payments};
use dtnext_contract::{find_endpoint, Endpoint, Method as ContractMethod, PostRoute, Route};
use http::header::{self, HeaderValue};
use http::uri::Authority;
use http::{HeaderMap, Method, Request};
use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Incoming};

use super::{bad_request, external_pay, handlers, multiplayer, not_found, unauthorized};
use crate::bindings::{PlayerContext, PlayerResponse};
use crate::capture::CaptureDraft;
use crate::state::ServerState;

// 战报和录像包含编码后的数据及外层 JSON。
const POST_BODY_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) struct GetContext<'a> {
    pub(crate) endpoint: &'static Endpoint,
    pub(crate) state: &'a ServerState,
    pub(crate) now: i64,
}

pub(crate) struct PostContext<'a> {
    pub(crate) endpoint: &'static Endpoint,
    pub(crate) state: &'a ServerState,
    pub(crate) uid: String,
    pub(crate) now: i64,
    pub(crate) clock: Clock,
    pub(crate) headers: &'a HeaderMap,
    scheme: &'a str,
    authority: OnceLock<Option<Authority>>,
}

impl PostContext<'_> {
    pub(crate) fn player(&self) -> PlayerContext<'_> {
        PlayerContext {
            state: self.state,
            uid: &self.uid,
            now: self.now,
            status: self.endpoint.status,
        }
    }

    pub(crate) fn accepts_gzip(&self) -> bool {
        header_text(self.headers, header::ACCEPT_ENCODING).is_some_and(|value| {
            value
                .as_bytes()
                .windows(4)
                .any(|part| part.eq_ignore_ascii_case(b"gzip"))
        })
    }

    pub(crate) fn content_type(&self) -> &str {
        header_text(self.headers, header::CONTENT_TYPE).unwrap_or_default()
    }

    fn authority(&self) -> Option<&Authority> {
        self.authority
            .get_or_init(|| {
                header_text(self.headers, header::HOST)?
                    .parse::<Authority>()
                    .ok()
                    .filter(|value| !value.as_str().contains('@'))
            })
            .as_ref()
    }

    pub(crate) fn host(&self) -> &str {
        self.authority().map_or("", Authority::host)
    }

    pub(crate) fn origin(&self) -> Option<String> {
        Some(format!("{}://{}", self.scheme, self.authority()?))
    }
}

fn header_text(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

pub(super) fn authenticate(headers: &HeaderMap, state: &ServerState) -> Option<String> {
    state.authenticate(header_text(headers, "uid"), header_text(headers, "secret"))
}

fn is_account(post: PostRoute) -> bool {
    matches!(
        post,
        PostRoute::Sdk(_)
            | PostRoute::Account(
                Account::CaptchaRegister
                    | Account::Login
                    | Account::OnlineLoginout
                    | Account::OnlinePing
            )
    )
}

fn is_appstore(post: PostRoute) -> bool {
    matches!(post, PostRoute::Payments(Payments::AppstoreUnavailable))
}

pub(crate) fn is_account_capture_path(path: &str) -> bool {
    find_endpoint(ContractMethod::Post, path)
        .and_then(Endpoint::post_route)
        .is_some_and(is_account)
}

pub(crate) fn is_appstore_payment_path(path: &str) -> bool {
    path.starts_with("/pay/")
        && find_endpoint(ContractMethod::Post, path)
            .and_then(Endpoint::post_route)
            .is_some_and(is_appstore)
}

fn private_path(path: &str, post: Option<PostRoute>) -> bool {
    dtnext_ops::gold::is_credential_path(path)
        || post.is_some_and(is_account)
        || (path.starts_with("/pay/") && post.is_some_and(is_appstore))
        || path.starts_with("/pay/external/")
        || matches!(
            path,
            "/pay/createOrder"
                | "/pay/createOrderV2"
                | "/pixelArt/review"
                | "/activity/arkhub/getPixelArt"
                | "/activity/arkhub/pixel"
        )
}

fn body_limit(path: &str, post: PostRoute) -> usize {
    if is_account(post) {
        8 * 1024
    } else if path.starts_with("/pay/external/")
        || matches!(
            post,
            PostRoute::Payments(
                Payments::CreateOrder | Payments::CreateOrderV2 | Payments::AppstoreUnavailable
            )
        )
    {
        external_pay::BODY_LIMIT
    } else if path.starts_with("/activity/arkhub/")
        || post == PostRoute::Arkhub(Arkhub::ReviewPixelArt)
    {
        crate::arkhub::BODY_LIMIT
    } else if path.starts_with("/gallery/") {
        crate::gallery::BODY_LIMIT
    } else if post == PostRoute::Multiplay(Multiplay::UploadClientLog) {
        multiplayer::multiplay::UPLOAD_BODY_LIMIT
    } else {
        POST_BODY_LIMIT
    }
}

pub(super) async fn handle(
    req: Request<Incoming>,
    clock: Clock,
    state: &ServerState,
) -> PlayerResponse {
    let path = req.uri().path();
    // 即使方法不匹配，也要按路径排除可能携带凭证的请求。
    let post = find_endpoint(ContractMethod::Post, path);
    let private = private_path(path, post.and_then(Endpoint::post_route));
    let endpoint = match *req.method() {
        Method::POST => post,
        Method::GET => find_endpoint(ContractMethod::Get, path),
        _ => None,
    };
    let mut capture = (!private && state.capture.enabled()).then(|| {
        let started = Instant::now();
        let draft = state.capture.begin(
            req.method().as_str(),
            path,
            req.uri().query().unwrap_or_default(),
            header_text(req.headers(), "uid").map(str::to_owned),
            header_text(req.headers(), header::USER_AGENT).map(str::to_owned),
        );
        (started, draft)
    });
    let mut response = match endpoint.and_then(|e| e.route.map(|route| (e, route))) {
        Some((endpoint, Route::Get(route))) => {
            let ctx = GetContext {
                endpoint,
                state,
                now: clock.server_time_seconds(),
            };
            let dispatch = handlers::dispatch_get(route, ctx, req.uri().query().unwrap_or_default());
            dtnext_shard::with_endpoint(endpoint.path, dispatch).await
        }
        Some((endpoint, Route::Post(route))) => {
            dispatch_post(
                req,
                endpoint,
                route,
                state,
                clock,
                capture.as_mut().map(|(_, draft)| draft),
            )
            .await
        }
        None => not_found(req.method(), path),
    };
    if private {
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
    } else if let Some((started, draft)) = capture {
        let body = response.body();
        state.capture.finish(
            draft,
            response.status().as_u16(),
            body.len(),
            (body.len() <= state.capture.body_limit()).then_some(body.as_ref()),
            started.elapsed().as_millis() as u64,
        );
    }
    response
}

async fn dispatch_post(
    req: Request<Incoming>,
    endpoint: &'static Endpoint,
    route: PostRoute,
    state: &ServerState,
    clock: Clock,
    draft: Option<&mut CaptureDraft>,
) -> PlayerResponse {
    let (parts, incoming) = req.into_parts();
    let headers = &parts.headers;
    let uid = if endpoint.auth {
        let Some(uid) = authenticate(headers, state) else {
            return if incoming.is_end_stream() {
                unauthorized()
            } else {
                close(unauthorized())
            };
        };
        uid
    } else {
        String::new()
    };
    // 完整消费正常请求体以保留 HTTP/1.1 keep-alive。
    let limit = body_limit(endpoint.path, route);
    let Ok(body) = read_body(incoming, limit, Duration::from_secs(30)).await else {
        return close(bad_request());
    };
    if let Some(draft) = draft {
        if matches!(
            route,
            PostRoute::Arkhub(Arkhub::SavePixelArt)
                | PostRoute::Multiplay(Multiplay::UploadClientLog)
                | PostRoute::Payments(Payments::CreateOrder | Payments::CreateOrderV2)
        ) {
            draft.omit_request_body(body.len());
        } else {
            draft.set_request_body(&body);
        }
        draft.set_uid(&uid);
    }
    let ctx = PostContext {
        endpoint,
        state,
        uid,
        now: clock.server_time_seconds(),
        clock,
        headers,
        scheme: parts.uri.scheme_str().unwrap_or("http"),
        authority: OnceLock::new(),
    };
    dtnext_shard::with_endpoint(endpoint.path, handlers::dispatch(route, ctx, body)).await
}

fn close(mut response: PlayerResponse) -> PlayerResponse {
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

pub(super) enum BodyError {
    Timeout,
    Invalid,
}

pub(super) async fn read_body(
    body: Incoming,
    limit: usize,
    timeout: Duration,
) -> Result<Bytes, BodyError> {
    if body.size_hint().lower() > limit as u64 {
        return Err(BodyError::Invalid);
    }
    tokio::time::timeout(timeout, Limited::new(body, limit).collect())
        .await
        .map_err(|_| BodyError::Timeout)?
        .map(|body| body.to_bytes())
        .map_err(|_| BodyError::Invalid)
}
