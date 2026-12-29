use super::*;

#[derive(Default)]
pub(super) struct ScanInfo {
    pub(super) ws: bool,
    pub(super) string_exotic: bool,
    pub(super) floatish: bool,
}

pub(super) fn skip_ws(b: &[u8], i: &mut usize) {
    while matches!(b.get(*i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        *i += 1;
    }
}

fn skip_ws_info(b: &[u8], i: &mut usize, info: &mut ScanInfo) {
    let start = *i;
    skip_ws(b, i);
    if *i != start {
        info.ws = true;
    }
}

pub(super) fn scan_string<'a>(b: &'a [u8], i: &mut usize) -> Result<&'a [u8]> {
    let start = *i;
    let mut j = start + 1;
    while let Some(offset) = b.get(j..).and_then(|rest| memchr::memchr2(b'"', b'\\', rest)) {
        j += offset;
        if b[j] == b'"' {
            *i = j + 1;
            return Ok(&b[start..*i]);
        }
        j += 2;
    }
    bail!("unterminated json string")
}

fn scan_string_info(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    let token = scan_string(b, i)?;
    if !info.string_exotic && memchr::memchr_iter(b'\\', token)
        .any(|pos| matches!(token.get(pos + 1), Some(b'u' | b'/')))
    {
        info.string_exotic = true;
    }
    Ok(())
}

pub(super) fn scan_value(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    skip_ws_info(b, i, info);
    let end = match b.get(*i) {
        Some(b'{') => b'}',
        Some(b'[') => b']',
        Some(b'"') => return scan_string_info(b, i, info),
        Some(_) => return scan_literal(b, i, info),
        None => bail!("unexpected end of json"),
    };
    *i += 1;
    skip_ws_info(b, i, info);
    if b.get(*i) == Some(&end) {
        *i += 1;
        return Ok(());
    }
    loop {
        if end == b'}' {
            if b.get(*i) != Some(&b'"') {
                bail!("expected json object key");
            }
            scan_string_info(b, i, info)?;
            skip_ws_info(b, i, info);
            if b.get(*i) != Some(&b':') {
                bail!("expected ':' in json object");
            }
            *i += 1;
        }
        scan_value(b, i, info)?;
        skip_ws_info(b, i, info);
        match b.get(*i) {
            Some(b',') => {
                *i += 1;
                skip_ws_info(b, i, info);
            }
            Some(&byte) if byte == end => {
                *i += 1;
                return Ok(());
            }
            _ => bail!("expected ',' or '{}' in json", char::from(end)),
        }
    }
}

fn scan_literal(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    let mut j = *i;
    let mut prev_digit = false;
    while j < b.len() {
        let c = b[j];
        if matches!(c, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
            break;
        }
        if prev_digit && (c == b'.' || c == b'e' || c == b'E') {
            info.floatish = true;
        }
        prev_digit = c.is_ascii_digit();
        j += 1;
    }
    if j == *i {
        bail!("unexpected byte in json value");
    }
    *i = j;
    Ok(())
}

/// 规范整数判定：只接受可被 i64 表示、且与 i64 十进制表示逐字节一致的数字 token。
pub(super) fn parse_int_token(token: &[u8]) -> Option<i64> {
    if token.len() > 20 {
        return None;
    }
    match token {
        [b'0'] => Some(0),
        [b'1'..=b'9', ..] | [b'-', b'1'..=b'9', ..] => {
            std::str::from_utf8(token).ok()?.parse().ok()
        }
        _ => None,
    }
}
