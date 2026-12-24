use crate::prelude::*;
use crate::tables::{ACTIVITY_CLASS, ACTIVITY_TABLE};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

const MAX_DECODED_BYTES: usize = 1024 * 1024;
const MAX_BASE64_BYTES: usize = MAX_DECODED_BYTES.div_ceil(3) * 4;
const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 16_384;

pub fn require_dyn_act_config(package: &Package, activity_id: &str) -> RuleResult<Value> {
    let root = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .or_internal("内容包缺少 ActivityTable")?;
    let entry = root
        .list("DynActs")
        .and_then(|rows| rows.find_by_str("Key", activity_id))
        .ok_or_else(|| {
            RuleError::bad_request(format!("活动 {activity_id} 缺少 DynActs 配置"))
        })?;
    let encoded = entry
        .table("Value")
        .and_then(|value| value.str("Base64"))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            RuleError::internal(format!("活动 {activity_id} 的 DynActs 数据无效"))
        })?;
    let decoded = decode_dyn_act(encoded);
    if decoded.as_object().is_none_or(Map::is_empty) {
        return Err(RuleError::internal(format!(
            "活动 {activity_id} 的 DynActs 配置无法解析"
        )));
    }
    Ok(decoded)
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Activity,
    Gacha,
}

// 卡池的 hg__internal__JObject 允许 Base64 填充与空白穿插，也允许文档尾部有多余字节。
pub fn decode_gacha_value(input: &str) -> Option<Value> {
    fn value(ch: u8) -> Option<u8> {
        Some(match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' || ch.is_ascii_whitespace() {
            continue;
        }
        let v = value(ch)?;
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    let mut entries = usize::MAX;
    document(&mut out.as_slice(), Source::Gacha, 0, &mut entries, false)
}

fn decode_dyn_act(input: &str) -> Value {
    if input.len() > MAX_BASE64_BYTES {
        return Value::Null;
    }
    let Ok(bytes) = STANDARD.decode(input) else {
        return Value::Null;
    };
    if bytes.len() > MAX_DECODED_BYTES {
        return Value::Null;
    }
    let mut input = bytes.as_slice();
    let mut entries = MAX_ENTRIES;
    match document(&mut input, Source::Activity, 0, &mut entries, false) {
        Some(value) if input.is_empty() => value,
        _ => Value::Null,
    }
}

fn take<'a>(input: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (value, remaining) = input.split_at_checked(len)?;
    *input = remaining;
    Some(value)
}

fn fixed<const N: usize>(input: &mut &[u8]) -> Option<[u8; N]> {
    take(input, N)?.try_into().ok()
}

fn length(input: &mut &[u8]) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(fixed(input)?)).ok()
}

fn document(
    input: &mut &[u8],
    source: Source,
    depth: usize,
    entries: &mut usize,
    array: bool,
) -> Option<Value> {
    let gacha = source == Source::Gacha;
    if depth >= MAX_DEPTH + usize::from(gacha) {
        return None;
    }
    let size = length(input)?.checked_sub(4)?;
    let mut body = take(input, size)?.strip_suffix(&[0])?;
    let mut object = Map::new();
    let mut values = Vec::new();
    while !body.is_empty() {
        *entries = entries.checked_sub(1)?;
        let [kind] = fixed(&mut body)?;
        let name_end = body.iter().position(|byte| *byte == 0)?;
        let name =
            std::str::from_utf8(take(&mut body, name_end + 1)?.strip_suffix(&[0])?).ok()?;
        let value = match kind {
            0x01 => {
                let value = f64::from_le_bytes(fixed(&mut body)?);
                if gacha && !value.is_finite() {
                    return None;
                }
                Value::from(value)
            }
            0x02 => {
                let size = length(&mut body)?;
                let bytes = take(&mut body, size)?.strip_suffix(&[0])?;
                Value::from(std::str::from_utf8(bytes).ok()?)
            }
            0x03 | 0x04 => document(&mut body, source, depth + 1, entries, kind == 0x04)?,
            0x08 => match fixed(&mut body)? {
                [0] => Value::Bool(false),
                [1] => Value::Bool(true),
                _ if gacha => Value::Bool(true),
                _ => return None,
            },
            0x0a => Value::Null,
            0x10 => Value::from(i32::from_le_bytes(fixed(&mut body)?)),
            0x09 if gacha => return None,
            0x09 | 0x12 => Value::from(i64::from_le_bytes(fixed(&mut body)?)),
            _ => return None,
        };
        if array {
            let sequential = if gacha {
                name.parse::<usize>().ok()? == values.len()
            } else {
                name == values.len().to_string()
            };
            if !sequential {
                return None;
            }
            values.push(value);
        } else if object.insert(name.to_owned(), value).is_some() {
            return None;
        }
    }
    Some(if array {
        Value::Array(values)
    } else {
        Value::Object(object)
    })
}
