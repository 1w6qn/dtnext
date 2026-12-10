//! GET 查询参数的契约类型和解码规则。

use std::borrow::Cow;

pub use crate::generated::query::*;

#[derive(Clone, Copy)]
pub(crate) enum Encoding {
    Raw,
    Percent { max_value_bytes: usize },
}

pub(crate) fn fields<'a, const N: usize>(
    raw: &'a str,
    names: [&str; N],
    ordered: bool,
    encoding: Encoding,
) -> Option<[Cow<'a, str>; N]> {
    let mut values = std::array::from_fn(|_| Cow::Borrowed(""));
    if raw.is_empty() {
        return (N == 0).then_some(values);
    }
    let mut seen = [false; N];
    for (position, pair) in raw.split('&').enumerate() {
        let (key, value) = pair.split_once('=')?;
        let index = names.iter().position(|&name| name == key)?;
        if seen[index] || (ordered && index != position) {
            return None;
        }
        values[index] = match encoding {
            Encoding::Raw => Cow::Borrowed(value),
            Encoding::Percent { max_value_bytes } => decode_percent(value, max_value_bytes)?,
        };
        seen[index] = true;
    }
    seen.iter().all(|&present| present).then_some(values)
}

fn decode_percent(value: &str, max_value_bytes: usize) -> Option<Cow<'_, str>> {
    if value.len() > max_value_bytes {
        return None;
    }
    let Some(first_escape) = value.find('%') else {
        return Some(Cow::Borrowed(value));
    };
    let mut decoded = Vec::with_capacity(value.len());
    decoded.extend_from_slice(&value.as_bytes()[..first_escape]);
    let mut input = value.as_bytes()[first_escape..].iter().copied();
    while let Some(byte) = input.next() {
        decoded.push(if byte == b'%' {
            let hi = char::from(input.next()?).to_digit(16)?;
            let lo = char::from(input.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok().map(Cow::Owned)
}
