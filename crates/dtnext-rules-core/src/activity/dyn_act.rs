//! 有限大小的动态活动 BSON 文档，来源为 activity_table.DynActs。

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dtnext_data::Package;
use serde_json::{Map, Value};

use crate::tables::{ACTIVITY_CLASS, ACTIVITY_TABLE};
use crate::RuleError;

const MAX_DECODED_BYTES: usize = 1024 * 1024;
const MAX_BASE64_BYTES: usize = MAX_DECODED_BYTES.div_ceil(3) * 4;
const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 16_384;

pub fn require_dyn_act_config(package: &Package, activity_id: &str) -> Result<Value, RuleError> {
    let root = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .ok_or_else(|| RuleError::internal("内容包缺少 ActivityTable"))?;
    let entry = root
        .list("DynActs")
        .and_then(|rows| rows.find_by_str("Key", activity_id))
        .ok_or_else(|| RuleError::bad_request(format!("活动 {activity_id} 缺少 DynActs 配置")))?;
    let encoded = entry
        .table("Value")
        .and_then(|value| value.str("Base64"))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 的 DynActs 数据无效")))?;
    let decoded = decode_dyn_act(encoded);
    if decoded.as_object().is_none_or(Map::is_empty) {
        return Err(RuleError::internal(format!(
            "活动 {activity_id} 的 DynActs 配置无法解析"
        )));
    }
    Ok(decoded)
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
    match document(&mut input, 0, &mut entries, false) {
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
    usize::try_from(i32::from_le_bytes(fixed(input)?)).ok()
}

fn document(input: &mut &[u8], depth: usize, entries: &mut usize, array: bool) -> Option<Value> {
    if depth >= MAX_DEPTH {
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
        let name = std::str::from_utf8(take(&mut body, name_end + 1)?.strip_suffix(&[0])?).ok()?;
        let value = match kind {
            0x01 => Value::from(f64::from_le_bytes(fixed(&mut body)?)),
            0x02 => {
                let size = length(&mut body)?;
                let bytes = take(&mut body, size)?.strip_suffix(&[0])?;
                Value::from(std::str::from_utf8(bytes).ok()?)
            }
            0x03 | 0x04 => document(&mut body, depth + 1, entries, kind == 0x04)?,
            0x08 => match fixed(&mut body)? {
                [0] => Value::Bool(false),
                [1] => Value::Bool(true),
                _ => return None,
            },
            0x0a => Value::Null,
            0x10 => Value::from(i32::from_le_bytes(fixed(&mut body)?)),
            0x09 | 0x12 => Value::from(i64::from_le_bytes(fixed(&mut body)?)),
            _ => return None,
        };
        if array {
            if name != values.len().to_string() {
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
