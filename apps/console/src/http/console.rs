mod messages;

use super::protocol::{only_get, ApiError, Reply};
use crate::backend::Backend;
use crate::ManageContext;
use bytes::Bytes;
use dtnext_i18n::Locale;
use http_body_util::Full;
use hyper::header::{CONTENT_LANGUAGE, CONTENT_TYPE, COOKIE};
use hyper::{HeaderMap, Method, Response, StatusCode};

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

pub(super) fn locale(headers: &HeaderMap) -> Locale {
    let cookie = headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    Locale::from_cookie(cookie)
}

pub(super) fn console<B: Backend>(
    ctx: &ManageContext<B>,
    method: &Method,
    headers: &HeaderMap,
    path: &str,
) -> Reply {
    if !ctx.cfg.enable_console {
        return Err(ApiError::not_found("控制台未启用"));
    }
    only_get(method)?;
    let mut response = Response::builder().status(StatusCode::OK);
    let (body, content_type) = match path {
        "/console" | "/console/" => {
            let locale = locale(headers);
            response = response.header(CONTENT_LANGUAGE, locale.tag());
            let html = locale.render(
                include_str!("../../templates/console.html"),
                messages::english,
            );
            (Bytes::from(html), "text/html; charset=utf-8")
        }
        "/console/static/console.css" => (
            Bytes::from_static(include_bytes!("../../static/console.css")),
            "text/css; charset=utf-8",
        ),
        _ => (
            Bytes::from_static(
                script!(
                    path,
                    "console",
                    "i18n",
                    "messages",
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
                )
                .as_bytes(),
            ),
            "text/javascript; charset=utf-8",
        ),
    };
    let resp = response
        .header(CONTENT_TYPE, content_type)
        .body(Full::new(body))
        .expect("static console response");
    Ok(resp)
}
