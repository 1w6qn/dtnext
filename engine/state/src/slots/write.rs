use super::*;

// 保持与 serde_json 一致的字节表示，220.0 不能缩写为 220。
pub(crate) fn write_f64(out: &mut Vec<u8>, value: f64) {
    if serde_json::to_writer(&mut *out, &value).is_err() {
        out.extend_from_slice(b"null");
    }
}

const DIGIT_PAIRS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

pub(crate) fn write_i64(out: &mut Vec<u8>, n: i64) {
    if n == 0 {
        out.push(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut v = n.unsigned_abs();
    while v >= 100 {
        let pair = ((v % 100) as usize) * 2;
        v /= 100;
        i -= 2;
        buf[i] = DIGIT_PAIRS[pair];
        buf[i + 1] = DIGIT_PAIRS[pair + 1];
    }
    if v >= 10 {
        let pair = (v as usize) * 2;
        i -= 2;
        buf[i] = DIGIT_PAIRS[pair];
        buf[i + 1] = DIGIT_PAIRS[pair + 1];
    } else {
        i -= 1;
        buf[i] = b'0' + v as u8;
    }
    if n < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[i..]);
}

pub(super) fn entry_head(key: &str) -> Arc<[u8]> {
    let mut head = Vec::with_capacity(key.len() + 4);
    head.push(b',');
    write_key_json(&mut head, key);
    head.push(b':');
    head.into()
}

pub(crate) fn encode_key_json(key: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(key.len() + 2);
    write_key_json(&mut out, key);
    out
}

pub(crate) fn write_key_json(out: &mut Vec<u8>, key: &str) {
    let simple = key.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\');
    if simple {
        out.push(b'"');
        out.extend_from_slice(key.as_bytes());
        out.push(b'"');
    } else {
        serde_json::to_writer(out, key).expect("string key is JSON");
    }
}
