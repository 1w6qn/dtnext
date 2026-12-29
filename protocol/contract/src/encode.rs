pub const EMPTY_DELTA: &[u8] = br#""modified":{},"deleted":{}"#;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part<'a> {
    I64(i64),
    Bool(bool),
    Json(&'a [u8]),
    OptionalJson(Option<&'a [u8]>),
    Delta(&'a [u8]),
}

/// 字段名已在生成期校验，不做转义。调用方须提供合法的 JSON 片段。
/// Delta 只接收对象内部的键值对，OptionalJson 为 None 时省略整个字段。
pub fn body(parts: &[(&str, Part<'_>)]) -> Vec<u8> {
    let capacity = parts.iter().fold(2, |size, (name, part)| {
        let value_len = match part {
            Part::I64(_) => 20,
            Part::Bool(_) => 5,
            Part::Json(raw) | Part::OptionalJson(Some(raw)) => raw.len(),
            Part::OptionalJson(None) => return size,
            Part::Delta(inner) => inner.len() + 2,
        };
        size + name.len() + 4 + value_len
    });
    let mut out = Vec::with_capacity(capacity);
    out.push(b'{');
    let fields = parts
        .iter()
        .filter(|(_, part)| !matches!(part, Part::OptionalJson(None)));
    for (index, (name, part)) in fields.enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.push(b'"');
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b"\":");
        match part {
            Part::I64(value) => serde_json::to_writer(&mut out, value).expect("encode i64"),
            Part::Bool(value) => out.extend_from_slice(if *value { b"true" } else { b"false" }),
            Part::Json(raw) | Part::OptionalJson(Some(raw)) => out.extend_from_slice(raw),
            Part::OptionalJson(None) => unreachable!(),
            Part::Delta(inner) => {
                out.push(b'{');
                out.extend_from_slice(inner);
                out.push(b'}');
            }
        }
    }
    out.push(b'}');
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorDef {
    pub status: u16,
    pub body: &'static str,
}

pub fn body_with_msg(def: ErrorDef, msg: &str) -> Vec<u8> {
    let Some((before, after)) = def.body.split_once("{msg}") else { return def.body.as_bytes().to_vec() };
    let quoted = serde_json::to_string(msg).expect("encode JSON string");
    let inner = &quoted[1..quoted.len() - 1];
    [before, inner, after].concat().into_bytes()
}

#[derive(Clone, Copy)]
pub enum PayCreateVersion {
    V1,
    V2,
}

impl PayCreateVersion {
    pub fn body(self, result: i64, id: &[u8], params: &[u8], message: &[u8]) -> Vec<u8> {
        match self {
            Self::V1 => crate::response::payments_create_order_body(result, id, params, message),
            Self::V2 => crate::response::payments_create_order_v2_body(result, id, params, message),
        }
    }
}
