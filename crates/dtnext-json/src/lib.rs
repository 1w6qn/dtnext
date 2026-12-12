//! Owned JSON decoding through simd-json, the Rust port of simdjson.
//! Serialization and the JSON/Serde data model are unchanged. Borrowed DTOs,
//! streaming decoders and raw byte spans should still use serde_json directly.

use serde::de::DeserializeOwned;
use serde_json::Value;
use simd_json::{Node, StaticNode, Tape};
use std::{any::TypeId, cell::RefCell, collections::HashSet, io::Read};

/// JSON 解码器允许的最大容器嵌套层数，写入带外层对象的记录时也要计入包装层。
pub const DEPTH_LIMIT: usize = 127;

/// 外层已占用的容器深度由调用方扣除，空容器也占一层。
pub fn fits_depth(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Object(fields) => remaining > 0 && fields.values().all(|v| fits_depth(v, remaining - 1)),
        Value::Array(items) => remaining > 0 && items.iter().all(|v| fits_depth(v, remaining - 1)),
        _ => true,
    }
}

// Typed SIMD decoding also builds a Serde DOM to preserve strict visitor
// semantics. Keep that intermediate limited to small DTOs; larger inputs
// decode into the target directly, without scratch, tape or intermediate DOM.
const TYPED_TAPE_INPUT_LIMIT: usize = 64 * 1024;
const REUSABLE_INPUT_LIMIT: usize = 4 * 1024 * 1024;

thread_local! {
    static BUFFERS: RefCell<simd_json::Buffers> = RefCell::new(simd_json::Buffers::default());
}

/// Decodes an owned value without changing the caller's immutable input.
///
/// Not for types with byte-exact RawValue fields or custom deserializers that
/// depend on the original lexemes; use serde_json directly for those types.
pub fn from_slice<T: DeserializeOwned + 'static>(input: &[u8]) -> serde_json::Result<T> {
    if let Some(value) = accelerated(input) {
        return Ok(value);
    }
    // Preserve original syntax/typing diagnostics and exceptional numerical
    // semantics, using the original unmodified input.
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

fn accelerated<T: DeserializeOwned + 'static>(input: &[u8]) -> Option<T> {
    let dynamic = TypeId::of::<T>() == TypeId::of::<Value>();
    if !dynamic && input.len() > TYPED_TAPE_INPUT_LIMIT {
        return None;
    }
    // Preserve strict surrogate handling for Unicode escapes. The original
    // typed map-key visitor also distinguishes raw numeric keys from escapes.
    let needs_original_escapes = if dynamic {
        input.windows(2).any(|pair| pair == b"\\u")
    } else {
        input.contains(&b'\\')
    };
    if input.starts_with(b"\xef\xbb\xbf") || needs_original_escapes {
        return None;
    }
    let mut scratch = input.to_vec();
    let tape = if input.len() <= REUSABLE_INPUT_LIMIT {
        BUFFERS.with(|buffers| {
            simd_json::to_tape_with_buffers(&mut scratch, &mut buffers.borrow_mut())
        })
    } else {
        simd_json::to_tape(&mut scratch)
    }
    .ok()?;
    if !compatible(&tape, dynamic) {
        return None;
    }
    if dynamic {
        // No intermediate DOM or second parse for the common untyped case.
        return tape.deserialize().ok();
    }
    // The upstream generic tape visitor can accept partially consumed
    // sequences (e.g. three elements for a two-field tuple). The standard
    // Value-to-Serde adapter enforces full consumption for typed DTOs.
    let value = tape.deserialize::<Value>().ok()?;
    serde_json::from_value(value).ok()
}

fn compatible(tape: &Tape<'_>, dynamic: bool) -> bool {
    let mut ends = [0; DEPTH_LIMIT];
    let mut depth = 0;
    let mut keys = HashSet::new();
    for (index, node) in tape.0.iter().enumerate() {
        while depth != 0 && index > ends[depth - 1] {
            depth -= 1;
        }
        match node {
            Node::Array { count, .. } | Node::Object { count, .. } => {
                if depth == DEPTH_LIMIT {
                    return false;
                }
                ends[depth] = index + count;
                depth += 1;
                if !dynamic {
                    if let Node::Object { len, .. } = node {
                        if *len > 1 && !unique_keys(&tape.0, index, *len, &mut keys) {
                            return false;
                        }
                    }
                }
            }
            // Default serde_json does not round all floats like simd-json.
            // Signed integer zero can denote the floating-point value -0.
            Node::Static(StaticNode::F64(_) | StaticNode::I64(0)) => return false,
            _ => {}
        }
    }
    true
}

fn unique_keys<'a>(
    nodes: &[Node<'a>],
    start: usize,
    len: usize,
    keys: &mut HashSet<&'a str>,
) -> bool {
    keys.clear();
    let mut key_index = start + 1;
    for _ in 0..len {
        let Some(Node::String(key)) = nodes.get(key_index) else {
            return false;
        };
        if !keys.insert(*key) {
            return false;
        }
        key_index += match nodes.get(key_index + 1) {
            Some(Node::Array { count, .. } | Node::Object { count, .. }) => count + 2,
            Some(_) => 2,
            None => return false,
        };
    }
    true
}
