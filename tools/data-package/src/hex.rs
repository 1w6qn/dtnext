pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub(crate) fn prefix(bytes: &[u8], n: usize) -> String {
    encode(&bytes[..bytes.len().min(n)])
}
