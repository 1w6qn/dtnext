use serde::de::DeserializeOwned;
use serde_json::Value;
use simd_json::{Node, StaticNode, Tape};
use std::{any::TypeId, cell::RefCell};

pub fn integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

pub const DEPTH_LIMIT: usize = 127;

/// 外层已占用的容器深度由调用方扣除，空容器也占一层。
pub fn fits_depth(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Object(fields) => remaining > 0 && fields.values().all(|v| fits_depth(v, remaining - 1)),
        Value::Array(items) => remaining > 0 && items.iter().all(|v| fits_depth(v, remaining - 1)),
        _ => true,
    }
}

const REUSABLE_INPUT_LIMIT: usize = 4 * 1024 * 1024;

thread_local! {
    static BUFFERS: RefCell<(Vec<u8>, simd_json::Buffers)> = RefCell::default();
}

pub fn from_slice<T: DeserializeOwned + 'static>(input: &[u8]) -> serde_json::Result<T> {
    if TypeId::of::<T>() != TypeId::of::<Value>()
        || input.starts_with(b"\xef\xbb\xbf")
        || input.windows(2).any(|pair| pair == b"\\u")
    {
        return serde_json::from_slice(input);
    }

    let decode = |(scratch, parser): &mut (Vec<u8>, simd_json::Buffers)| {
        scratch.clear();
        scratch.extend_from_slice(input);
        decode_value(simd_json::to_tape_with_buffers(scratch, parser).ok()?)
    };
    let value = if input.len() <= REUSABLE_INPUT_LIMIT {
        BUFFERS.with(|buffers| decode(&mut buffers.borrow_mut()))
    } else {
        decode(&mut Default::default())
    };
    value.map_or_else(|| serde_json::from_slice(input), Ok)
}

pub fn from_str<T: DeserializeOwned + 'static>(input: &str) -> serde_json::Result<T> {
    from_slice(input.as_bytes())
}

fn decode_value<T: DeserializeOwned>(tape: Tape<'_>) -> Option<T> {
    let mut ends = [0; DEPTH_LIMIT];
    let mut depth = 0;
    for (index, node) in tape.0.iter().enumerate() {
        while depth != 0 && index > ends[depth - 1] {
            depth -= 1;
        }
        match node {
            Node::Array { count, .. } | Node::Object { count, .. } => {
                if depth == DEPTH_LIMIT {
                    return None;
                }
                ends[depth] = index + count;
                depth += 1;
            }
            // 浮点舍入和 -0 的表示以 serde_json 为准。
            Node::Static(StaticNode::F64(_) | StaticNode::I64(0)) => return None,
            _ => {}
        }
    }
    tape.deserialize().ok()
}
