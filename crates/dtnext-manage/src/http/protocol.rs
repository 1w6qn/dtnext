use crate::backend::ControlError;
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
    if method == Method::GET || method == Method::HEAD {
        Ok(())
    } else {
        Err(ApiError::method_not_allowed())
    }
}

pub(super) fn only_post(method: &Method) -> Result<(), ApiError> {
    if method == Method::POST {
        Ok(())
    } else {
        Err(ApiError::method_not_allowed())
    }
}

fn check_declared_len(headers: &HeaderMap, max: usize) -> Result<(), ApiError> {
    if let Some(len) = headers
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        if len > max as u64 {
            return Err(ApiError::too_large(format!("请求体超过上限 {} 字节", max)));
        }
    }
    Ok(())
}

pub(super) async fn read_body(
    headers: &HeaderMap,
    body: Incoming,
    max: usize,
) -> Result<Bytes, ApiError> {
    check_declared_len(headers, max)?;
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
            ApiError::too_large(format!("请求体超过上限 {} 字节", max))
        } else {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "ADMIN_INVALID_PARAM",
                format!("读取请求体失败: {err}"),
            )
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

pub(super) fn json_ok(rid: &str, data: impl Serialize) -> Reply {
    let bytes = serde_json::to_vec(&Success {
        ok: true,
        request_id: rid,
        data,
    })
    .map_err(|err| {
        tracing::error!(request_id = rid, %err, "admin response encoding failed");
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ADMIN_RESPONSE_ENCODING",
            "管理响应编码失败",
        )
    })?;
    Ok(json_response(StatusCode::OK, bytes))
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

    pub(super) fn delivery(error: ControlError) -> Self {
        match error {
            ControlError::Unavailable => Self::shard_unavailable(),
            ControlError::NotAdmitted => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_WRITE_NOT_SENT",
                "写入未提交，控制通道暂不可用。",
            ),
            ControlError::OutcomeUnknown => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_WRITE_OUTCOME_UNKNOWN",
                "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。",
            ),
        }
    }

    pub(super) fn shard_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "ADMIN_SHARD_UNAVAILABLE",
            "分片不可用",
        )
    }

    pub(super) fn method_not_allowed() -> Self {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "ADMIN_METHOD_NOT_ALLOWED",
            "方法不允许",
        )
    }

    pub(super) fn into_response(self, rid: &str) -> Response<Full<Bytes>> {
        let body = json!({
            "ok": false,
            "requestId": rid,
            "error": { "code": self.code, "msg": self.msg },
        });
        json_response(self.status, body.to_string().into_bytes())
    }
}
