use super::*;

fn sensitive(name: &str) -> bool {
    let n: String = decode_form(name)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    [
        "token",
        "secret",
        "password",
        "passwd",
        "authorization",
        "signature",
        "cookie",
        "credential",
        "privatekey",
        "apikey",
        "accesskey",
        "sessionid",
        "sessionkey",
        "phone",
        "email",
    ]
    .iter()
    .any(|part| n.contains(part))
        || n.ends_with("sign")
        || n.ends_with("auth")
        || matches!(
            n.as_str(),
            "signature" | "pwd" | "cred" | "authcode" | "smscode" | "verificationcode" | "captcha"
        )
}

pub(super) fn decode_form(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(high), Some(low)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn redact_pairs(s: &str) -> String {
    s.split('&')
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            if sensitive(key) {
                format!("{key}=%3CREDACTED%3E")
            } else if part.contains('=') {
                format!("{key}={value}")
            } else {
                key.into()
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

pub(super) fn redact_url(url: &str) -> String {
    let base = url.split('#').next().unwrap_or("");
    let (path, query) = base
        .split_once('?')
        .map_or((base, None), |(p, q)| (p, Some(q)));
    let path = if let Some((scheme, rest)) = path.split_once("://") {
        let end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some((_, host)) = authority.rsplit_once('@') {
            format!("{scheme}://%3CREDACTED%3E@{host}{}", &rest[end..])
        } else {
            path.into()
        }
    } else {
        path.into()
    };
    query.map_or_else(|| path.clone(), |q| format!("{path}?{}", redact_pairs(q)))
}

fn redact_json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                if sensitive(key) {
                    *v = REDACTED.into();
                } else {
                    redact_json(v);
                }
            }
        }
        Value::Array(list) => {
            for v in list {
                redact_json(v);
            }
        }
        _ => (),
    }
}

pub(super) fn message(p: &Value, capture: bool, limit: usize) -> Message {
    let mut headers = BTreeMap::new();
    let mut bytes = 0;
    if let Some(map) = p["headers"].as_object() {
        for (key, value) in map.iter().take(128) {
            if key.len() > 256 {
                continue;
            }
            let raw = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            if raw.len() > 8192 {
                continue;
            }
            let value = if sensitive(key) {
                REDACTED.into()
            } else if matches!(
                key.to_ascii_lowercase().as_str(),
                "location" | "content-location" | "referer" | "referrer" | "origin"
            ) {
                redact_url(&raw)
            } else {
                raw
            };
            bytes += key.len() + value.len();
            if bytes > MAX_HEADER_BYTES {
                break;
            }
            headers.insert(key.clone(), value);
        }
    }
    let raw = p["body"].as_str();
    let body_bytes = p["bodyBytes"]
        .as_u64()
        .unwrap_or_else(|| raw.map_or(0, |s| s.len() as u64))
        .max(raw.map_or(0, |s| s.len() as u64));
    let truncated = p["bodyTruncated"] == true
        || body_bytes > limit as u64
        || raw.is_some_and(|s| body_bytes > s.len() as u64);
    let mut result = Message {
        body_scope: (p["bodyScope"] == "qt-unread-buffer").then_some("qt-unread-buffer"),
        headers,
        body: None,
        body_bytes,
        body_bytes_known: p["bodyBytesKnown"] != false,
        body_truncated: truncated,
        body_captured: false,
    };
    if !capture || truncated {
        return result;
    }
    let Some(raw) = raw else {
        return result;
    };
    let safe = if raw.is_empty() {
        Some(String::new())
    } else if let Ok(mut json) = dtnext_json::from_str::<Value>(raw) {
        redact_json(&mut json);
        Some(json.to_string())
    } else if raw.contains('=') && !raw.contains(['\r', '\n', '{', '}']) {
        Some(redact_pairs(raw))
    } else {
        None
    };
    if let Some(safe) = safe {
        if safe.len() <= limit {
            result.body = Some(safe);
            result.body_captured = true;
        } else {
            result.body_truncated = true;
        }
    }
    result
}
