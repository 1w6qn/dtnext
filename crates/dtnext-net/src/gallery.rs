//! 形艺特辑的传输边界：V1 JSON、V2 multipart 与 JPEG；不在网络线程访问玩家状态。
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{Map, Value};

pub const BODY_LIMIT: usize = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;

pub fn parse(action: &str, content_type: &str, body: &[u8]) -> Option<(Value, Option<String>)> {
    if body.len() > BODY_LIMIT {
        return None;
    }
    let mut image = None;
    let mut value: Map<String, Value> = if content_type
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        if action != "saveDiyMagazineV2" {
            return None;
        }
        let mut json = None;
        for (name, data) in crate::multipart::parts(content_type, body)? {
            match name {
                "json" | "magazine" => {
                    if json.is_some() {
                        return None;
                    }
                    let v: Value = dtnext_json::from_slice(data).ok()?;
                    json = Some(if name == "magazine" {
                        serde_json::json!({"magazine": v})
                    } else {
                        v
                    });
                }
                "thumbnail" | "thumbnail.jpg" => {
                    if image.is_some() || !jpeg(data) {
                        return None;
                    }
                    image = Some(STANDARD.encode(data));
                }
                _ => return None,
            }
        }
        json?.as_object()?.clone()
    } else {
        dtnext_json::from_slice(body).ok()?
    };
    if action.starts_with("saveDiyMagazine") {
        if let Some(value) = value.remove("thumbnail") {
            if image.is_some() {
                return None;
            }
            let text = value.as_str()?;
            if !text.is_empty() {
                let text = text.strip_prefix("data:image/jpeg;base64,").unwrap_or(text);
                let bytes = STANDARD.decode(text).ok()?;
                if !jpeg(&bytes) {
                    return None;
                }
                image = Some(STANDARD.encode(bytes));
            }
        } else if action == "saveDiyMagazineV1" {
            return None;
        }
    }
    Some((Value::Object(value), image))
}

fn jpeg(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && bytes.len() <= IMAGE_LIMIT
        && bytes.starts_with(&[0xff, 0xd8])
        && bytes.ends_with(&[0xff, 0xd9])
}

pub fn decode_image(text: &[u8]) -> Option<Vec<u8>> {
    if text.len() > IMAGE_LIMIT.div_ceil(3) * 4 {
        return None;
    }
    let data = STANDARD.decode(text).ok()?;
    jpeg(&data).then_some(data)
}

pub fn query(query: &str) -> Option<(String, String, i64)> {
    let mut fields = Map::new();
    for part in query.split('&') {
        let (key, value) = part.split_once('=')?;
        let decoded = unescape(value)?;
        if fields
            .insert(key.to_string(), Value::String(decoded))
            .is_some()
        {
            return None;
        }
    }
    if fields.len() != 3 {
        return None;
    }
    Some((
        fields.get("uid")?.as_str()?.to_string(),
        fields.get("leafId")?.as_str()?.to_string(),
        fields.get("version")?.as_str()?.parse().ok()?,
    ))
}

fn unescape(value: &str) -> Option<String> {
    if value.len() > 512 {
        return None;
    }
    let mut bytes = Vec::new();
    let mut input = value.bytes();
    while let Some(b) = input.next() {
        bytes.push(if b == b'%' {
            let hi = (input.next()? as char).to_digit(16)?;
            let lo = (input.next()? as char).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    String::from_utf8(bytes).ok()
}
