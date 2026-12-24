use super::protocol::{only_get, ApiError};
use crate::backend::Backend;
use crate::ManageContext;
use bytes::Bytes;
use http_body_util::Full;
use hyper::header::CONTENT_TYPE;
use hyper::{Method, Response, StatusCode};

pub(super) fn console<B: Backend>(
    ctx: &ManageContext<B>,
    method: &Method,
    path: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    if !ctx.cfg.enable_console {
        return Err(ApiError::not_found("控制台未启用"));
    }
    only_get(method)?;
    let (body, content_type): (&'static str, &'static str) = match path {
        "/console" | "/console/" => (
            include_str!("../../templates/console.html"),
            "text/html; charset=utf-8",
        ),
        "/console/static/console.css" => (
            include_str!("../../static/console.css"),
            "text/css; charset=utf-8",
        ),
        "/console/static/modules.js" => (
            include_str!("../../static/modules.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/players.js" => (
            include_str!("../../static/players.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/player-backup.js" => (
            include_str!("../../static/player-backup.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/player-mail.js" => (
            include_str!("../../static/player-mail.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/capture.js" => (
            include_str!("../../static/capture.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/console.js" => (
            include_str!("../../static/console.js"),
            "text/javascript; charset=utf-8",
        ),
        _ => return Err(ApiError::not_found("页面不存在")),
    };
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("static console response");
    Ok(resp)
}
