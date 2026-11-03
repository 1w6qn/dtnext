//! 协议契约（M0）：端点表由 tools/contract-gen 从 contracts/endpoints.json 生成。
//!
//! 目标（design §6）：请求/响应类型、校验器、编码器都由客户端契约生成；
//! 当前只有端点骨架，类型与校验在后续 M0 步骤补齐。

pub mod generated;

pub use generated::{all, find_by_path, find_by_service, implemented, Endpoint, EnvelopeKind, Method};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_time_routes_present() {
        let general = find_by_path("/general/v1/server_time").expect("general server_time");
        assert_eq!(general.method, Method::Get);
        assert!(general.implemented);
        assert_eq!(general.response, "ServerTimeResponse");

        let auth = find_by_path("/auth/general/v1/server_time").expect("auth server_time");
        assert_eq!(auth.method, Method::Get);
        assert!(auth.implemented);
    }

    #[test]
    fn service_lookup_normalizes_leading_slash() {
        assert!(find_by_service("account/login").is_some());
        assert!(find_by_service("/account/login").is_some());
        assert!(find_by_service("account/does-not-exist").is_none());
    }

    #[test]
    fn endpoints_sorted_by_path() {
        let paths: Vec<&str> = all().iter().map(|e| e.path).collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
    }
}
