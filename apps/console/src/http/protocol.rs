use super::{AdminRequest, Backend};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use hyper::{Method, Response, StatusCode};
use serde::Serialize;
use serde_json::json;

pub(super) type Reply = Result<Response<Full<Bytes>>, ApiError>;

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
                   connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";

pub(super) fn only_get(method: &Method) -> Result<(), ApiError> {
    crate::auth::is_read(method).then_some(()).ok_or_else(ApiError::method_not_allowed)
}

pub(super) fn only_post(method: &Method) -> Result<(), ApiError> {
    (method == Method::POST).then_some(()).ok_or_else(ApiError::method_not_allowed)
}

pub(super) async fn read_body(
    headers: &HeaderMap,
    body: Incoming,
    max: usize,
) -> Result<Bytes, ApiError> {
    let too_large = || ApiError::too_large(format!("请求体超过上限 {max} 字节"));
    if headers
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .is_some_and(|len| len > max as u64)
    {
        return Err(too_large());
    }
    let read = Limited::new(body, max).collect();
    let result = tokio::time::timeout(std::time::Duration::from_secs(30), read)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::REQUEST_TIMEOUT,
                "ADMIN_BODY_TIMEOUT",
                "读取请求体超时",
            )
        })?;
    let collected = result.map_err(|err| {
        if err.is::<LengthLimitError>() {
            too_large()
        } else {
            ApiError::invalid_param(format!("读取请求体失败: {err}"))
        }
    })?;
    Ok(collected.to_bytes())
}

pub(super) fn parse_input<T: serde::de::DeserializeOwned + 'static>(
    body: &[u8],
    message: &str,
) -> Result<T, ApiError> {
    dtnext_json::from_slice(body).map_err(|_| ApiError::invalid_param(message))
}

fn json_response(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body)))
        .expect("admin json response")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Success<'a, T> {
    ok: bool,
    request_id: &'a str,
    data: T,
}

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) fn ok(&self, data: impl Serialize) -> Reply {
        let bytes = serde_json::to_vec(&Success {
            ok: true,
            request_id: self.rid,
            data,
        })
        .map_err(|err| {
            tracing::error!(request_id = self.rid, %err, "admin response encoding failed");
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "ADMIN_RESPONSE_ENCODING",
                "管理响应编码失败",
            )
        })?;
        Ok(json_response(StatusCode::OK, bytes))
    }
}

pub(super) fn with_security(
    mut resp: Response<Full<Bytes>>,
    cache: &'static str,
) -> Response<Full<Bytes>> {
    let headers = resp.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("cache-control", HeaderValue::from_static(cache));
    headers.insert("content-security-policy", HeaderValue::from_static(CSP));
    resp
}

pub(super) struct ApiError {
    status: StatusCode,
    code: &'static str,
    msg: String,
}

impl ApiError {
    pub(super) fn new(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status,
            code,
            msg: msg.into(),
        }
    }

    pub(super) fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "ADMIN_UNAUTHORIZED",
            "缺少或无效的管理凭据",
        )
    }

    pub(super) fn forbidden_origin() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_ORIGIN",
            "请求来源不在允许列表",
        )
    }

    pub(super) fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "ADMIN_NOT_FOUND", msg)
    }

    pub(super) fn invalid_param(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "ADMIN_INVALID_PARAM", msg)
    }

    pub(super) fn too_large(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, "ADMIN_TOO_LARGE", msg)
    }

    pub(super) fn timeout() -> Self {
        Self::new(
            StatusCode::GATEWAY_TIMEOUT,
            "ADMIN_TIMEOUT",
            "分片读请求超时",
        )
    }

    pub(super) fn shard_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "ADMIN_SHARD_UNAVAILABLE",
            "分片不可用",
        )
    }

    fn method_not_allowed() -> Self {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "ADMIN_METHOD_NOT_ALLOWED",
            "方法不允许",
        )
    }

    pub(super) fn into_response(self, rid: &str, locale: dtnext_i18n::Locale) -> Response<Full<Bytes>> {
        let message = match locale {
            dtnext_i18n::Locale::ZhCn => self.msg,
            dtnext_i18n::Locale::EnUs => dtnext_i18n::admin::english(&self.msg).unwrap_or(self.msg),
        };
        let body = json!({
            "ok": false,
            "requestId": rid,
            "error": { "code": self.code, "msg": message },
        });
        json_response(self.status, body.to_string().into_bytes())
    }
}
