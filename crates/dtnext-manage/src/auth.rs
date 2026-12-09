//! 鉴权辅助：从请求头取 Bearer / Cookie / Origin，供 HTTP 层使用。
//!
//! 只读请求头，不接触 body，便于在 \`into_parts()\` 之后继续使用。

use hyper::header::HeaderMap;

/// \`Authorization: Bearer <token>\`（大小写前缀都接受）。
pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get("authorization")?.to_str().ok()?;
    value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
        .map(|s| s.trim().to_string())
}

/// 取指定名字的 Cookie 值（不做解码：会话 id 是 hex）。
pub fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let header = headers.get("cookie")?.to_str().ok()?;
    for part in header.split(';') {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim() == name {
            return Some(value.trim().to_string());
        }
    }
    None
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
    same_origin || allowed
        .split(',')
        .map(|s| s.trim())
        .any(|s| !s.is_empty() && s == origin)
}
