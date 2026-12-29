use hyper::header::HeaderMap;
use hyper::Method;

pub(crate) fn is_read(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
}

/// \`Authorization: Bearer <token>\`（大小写前缀都接受）。
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get("authorization")?.to_str().ok()?;
    value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
        .map(str::trim)
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let header = headers.get("cookie")?.to_str().ok()?;
    header.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key.trim() == name).then(|| value.trim())
    })
}

/// 允许 HTTP 同源与显式配置的额外 Origin。
pub fn origin_allowed(headers: &HeaderMap, allowed: &str) -> bool {
    let Some(origin) = headers.get("origin") else {
        return true; // 非浏览器/同源导航不带 Origin
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let same_origin = headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|host| origin.strip_prefix("http://") == Some(host));
    same_origin
        || allowed
            .split(',')
            .map(|s| s.trim())
            .any(|s| !s.is_empty() && s == origin)
}
