use serde::de::DeserializeOwned;
use serde_json::Value;
use simd_json::{Node, StaticNode, Tape};
use std::{any::TypeId, cell::RefCell, io::Read};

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
    // 结构化目标直接解码，避免先构造完整 Value 再走第二遍反序列化。
    if TypeId::of::<T>() == TypeId::of::<Value>()
        && !input.starts_with(b"\xef\xbb\xbf")
        && !input.windows(2).any(|pair| pair == b"\\u")
    {
        let value = if input.len() <= REUSABLE_INPUT_LIMIT {
            BUFFERS.with(|buffers| {
                let mut buffers = buffers.borrow_mut();
                let (scratch, simd) = &mut *buffers;
                scratch.clear();
                scratch.extend_from_slice(input);
                let tape = simd_json::to_tape_with_buffers(scratch, simd).ok()?;
                decode_value(tape)
            })
        } else {
            let mut scratch = input.to_vec();
            simd_json::to_tape(&mut scratch).ok().and_then(decode_value)
        };
        if let Some(value) = value {
            return Ok(value);
        }
    }
    serde_json::from_slice(input)
}

pub fn from_str<T: DeserializeOwned + 'static>(input: &str) -> serde_json::Result<T> {
    from_slice(input.as_bytes())
}

/// Use for finite, caller-bounded streams. This consumes the whole stream.
pub fn from_reader<R: Read, T: DeserializeOwned + 'static>(mut reader: R) -> serde_json::Result<T> {
    let mut input = Vec::new();
    reader
        .read_to_end(&mut input)
        .map_err(serde_json::Error::io)?;
    from_slice(&input)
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
            // Default serde_json does not round all floats like simd-json.
            // Signed integer zero can denote the floating-point value -0.
            Node::Static(StaticNode::F64(_) | StaticNode::I64(0)) => return None,
            _ => {}
        }
    }
    tape.deserialize().ok()
}
