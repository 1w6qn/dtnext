//! `dynActs.<id>.base64` 中已确认的动态活动字段。
//!
//! 语法依据 `D:/develop/DoctorateTs/app/game/modules/activities/shared/dyn-act-decode.ts`：
//! 解码后从偏移 4 开始读取重复的 `[类型标记][ASCII 名称 NUL][值]`。已确认的字符串和
//! 嵌套字段在名称后带 `[u32 LE 字节长度][值字节]`。`act1access`、`act2access`、
//! `act3access` 样本中，类型标记 `0x12` 表示 little-endian i64。

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value};

const MAX_DECODED_BYTES: usize = 1024 * 1024;
const MAX_BASE64_BYTES: usize = MAX_DECODED_BYTES.div_ceil(3) * 4;
const MAX_NAME_BYTES: usize = 128;
const MAX_DEPTH: usize = 8;
const MAX_ENTRIES: usize = 4096;

/// 解码一个动态活动配置。输入无效、超限或没有可识别条目时返回空对象。
pub fn decode_dyn_act(input: &str) -> Value {
    if input.len() > MAX_BASE64_BYTES {
        return Value::Object(Map::new());
    }

    let Ok(bytes) = STANDARD.decode(input) else {
        return Value::Object(Map::new());
    };
    if bytes.len() < 8 || bytes.len() > MAX_DECODED_BYTES {
        return Value::Object(Map::new());
    }

    // 本地 activity_table.json 的 41 个 dynActs 样本中，前缀均等于含前缀的完整缓冲长度。
    let declared_total = u32::from_le_bytes(
        bytes[..4]
            .try_into()
            .expect("four-byte total length was bounds-checked"),
    );
    if declared_total as usize != bytes.len() {
        return Value::Object(Map::new());
    }

    // 条目从前缀之后开始，且不把条目字段改按偏移解释。
    let mut remaining_entries = MAX_ENTRIES;
    let fields = read_entries(&bytes, 4, bytes.len(), 0, &mut remaining_entries);
    Value::Object(fields)
}

fn read_entries(
    bytes: &[u8],
    start: usize,
    end: usize,
    depth: usize,
    remaining_entries: &mut usize,
) -> Map<String, Value> {
    let mut fields = Map::new();
    if depth >= MAX_DEPTH {
        return fields;
    }

    let mut cursor = start;
    while cursor < end && *remaining_entries > 0 {
        let Some((name, length_at)) = read_name(bytes, cursor, end) else {
            cursor += 1;
            continue;
        };

        let marker = cursor
            .checked_sub(1)
            .and_then(|index| bytes.get(index))
            .copied()
            .unwrap_or_default();
        if marker == 0x12 {
            let Some(value_end) = length_at.checked_add(8) else {
                break;
            };
            if value_end > end {
                break;
            }
            *remaining_entries -= 1;
            let value = i64::from_le_bytes(
                bytes[length_at..value_end]
                    .try_into()
                    .expect("eight-byte integer was bounds-checked"),
            );
            fields.insert(name, Value::from(value));
            cursor = value_end;
            continue;
        }

        let Some(length_end) = length_at.checked_add(4) else {
            break;
        };
        if length_end > end {
            break;
        }

        let value_start = length_end;
        let value_len = u32::from_le_bytes(
            bytes[length_at..length_end]
                .try_into()
                .expect("four-byte length was bounds-checked"),
        ) as usize;
        *remaining_entries -= 1;

        if value_len == 0 {
            cursor = value_start;
            continue;
        }

        let Some(value_end) = value_start.checked_add(value_len) else {
            break;
        };
        if value_end > end {
            // The declared span has no trusted recovery point. Stop this sequence.
            break;
        }
        cursor = value_end;

        let value_bytes = &bytes[value_start..value_end];
        if let Some(text) = read_ascii_string(value_bytes) {
            fields.insert(name, Value::String(text));
            continue;
        }

        if depth + 1 < MAX_DEPTH {
            let nested = read_entries(bytes, value_start, value_end, depth + 1, remaining_entries);
            if !nested.is_empty() {
                fields.insert(name, Value::Object(nested));
            }
        }
    }

    fields
}

fn read_name(bytes: &[u8], start: usize, end: usize) -> Option<(String, usize)> {
    if start >= end {
        return None;
    }

    let name_end_limit = start.saturating_add(MAX_NAME_BYTES).min(end);
    let nul_at = bytes[start..name_end_limit]
        .iter()
        .position(|byte| *byte == 0)?
        + start;
    if nul_at == start
        || !bytes[start..nul_at]
            .iter()
            .all(|byte| (0x20..=0x7e).contains(byte))
    {
        return None;
    }

    let name = std::str::from_utf8(&bytes[start..nul_at]).ok()?.to_owned();
    Some((name, nul_at + 1))
}

fn read_ascii_string(bytes: &[u8]) -> Option<String> {
    let content_end = match bytes.iter().position(|byte| *byte == 0) {
        Some(nul_at) if nul_at + 1 == bytes.len() => nul_at,
        Some(_) => return None,
        None => bytes.len(),
    };
    let content = &bytes[..content_end];
    if !content.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
        return None;
    }
    std::str::from_utf8(content).ok().map(str::to_owned)
}
