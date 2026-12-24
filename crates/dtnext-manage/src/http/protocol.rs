use crate::backend::ControlError;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use hyper::{Method, Response, StatusCode};
use serde_json::{json, Value};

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

/// 限量读取请求体：先按 content-length 拒绝，再按实际字节数兜底（防 chunked 绕过）。
pub(super) async fn read_body(
    headers: &HeaderMap,
    body: Incoming,
    max: usize,
) -> Result<Bytes, ApiError> {
    check_declared_len(headers, max)?;
    let read = Limited::new(body, max).collect();
    let result = tokio::time::timeout(std::time::Duration::from_secs(30), read)
        .await
        .map_err(|_| ApiError::new(StatusCode::REQUEST_TIMEOUT, "ADMIN_BODY_TIMEOUT", "读取请求体超时"))?;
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

pub(super) fn json_field(body: &Bytes, name: &str) -> Option<String> {
    let mut value: Value = dtnext_json::from_slice(body).ok()?;
    match value.get_mut(name)?.take() {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn json_response(status: StatusCode, body: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body.to_string())))
        .expect("admin json response")
}

pub(super) fn json_ok(rid: &str, data: Value) -> Response<Full<Bytes>> {
    let mut body = json!({ "ok": true, "requestId": rid });
    body["data"] = data;
    json_response(StatusCode::OK, body)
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

pub(super) fn query_param(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        if pct_decode(key, true) == name {
            return Some(pct_decode(value, true));
        }
    }
    None
}

pub(super) fn decode_path_segment(input: &str) -> String {
    pct_decode(input, false)
}

fn pct_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi * 16 + lo) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
        json_response(
            self.status,
            json!({
                "ok": false,
                "requestId": rid,
                "error": { "code": self.code, "msg": self.msg },
            }),
        )
    }
}
