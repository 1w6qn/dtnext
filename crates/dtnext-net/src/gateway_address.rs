use std::net::{IpAddr, SocketAddr};

pub(crate) fn resolve(address: &(u16, Option<String>), request_host: &str) -> Option<String> {
    let (port, host) = address;
    let host = host.as_deref().unwrap_or(request_host);
    let ip = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = ip.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, *port).to_string());
    }
    hostname(host, *port)
}

pub(crate) fn hostname(host: &str, port: u16) -> Option<String> {
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        return None;
    }
    Some(format!("{host}:{port}"))
}
