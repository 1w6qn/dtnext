use super::protocol::{only_get, ApiError, Reply};
use crate::backend::Backend;
use crate::ManageContext;
use bytes::Bytes;
use http_body_util::Full;
use hyper::header::CONTENT_TYPE;
use hyper::{Method, Response, StatusCode};

macro_rules! script {
    ($path:expr, $($name:literal),+ $(,)?) => {
        match $path {
            $(concat!("/console/static/", $name, ".js") => include_str!(concat!(
                "../../static/", $name, ".js"
            )),)+
            _ => return Err(ApiError::not_found("页面不存在")),
        }
    };
}

pub(super) fn console<B: Backend>(ctx: &ManageContext<B>, method: &Method, path: &str) -> Reply {
    if !ctx.cfg.enable_console {
        return Err(ApiError::not_found("控制台未启用"));
    }
    only_get(method)?;
    let (body, content_type) = match path {
        "/console" | "/console/" => (
            include_str!("../../templates/console.html"),
            "text/html; charset=utf-8",
        ),
        "/console/static/console.css" => (
            include_str!("../../static/console.css"),
            "text/css; charset=utf-8",
        ),
        _ => (
            script!(
                path,
                "console",
                "api",
                "ui",
                "overview",
                "modules",
                "bridge",
                "players",
                "players/panel",
                "players/timeline",
                "players/backup",
                "players/mail",
                "capture",
            ),
            "text/javascript; charset=utf-8",
        ),
    };
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("static console response");
    Ok(resp)
}
