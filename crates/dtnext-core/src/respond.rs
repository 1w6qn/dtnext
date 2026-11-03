//! 协议响应构造（M0：server_time）。
//!
//! 响应体必须与旧实现逐字节一致：
//! - 根/game 路由: {"status":0,"msg":"OK","data":{"serverTime":<n>,"isHoliday":false}}
//! - auth 路由:    {"status":0,"type":"A","msg":"OK","data":{...}}
//!
//! 注意：这里手工定序。后续契约生成器产出通用编码器后，本模块作为 golden 基准保留。

/// server_time 响应体（无 type 字段，根/game 路由）。
pub fn server_time_body(server_time: i64) -> Vec<u8> {
    format!(
        "{{\"status\":0,\"msg\":\"OK\",\"data\":{{\"serverTime\":{},\"isHoliday\":false}}}}",
        server_time
    )
    .into_bytes()
}

/// server_time 响应体（auth 路由，带 type 字段）。
pub fn server_time_body_auth(server_time: i64) -> Vec<u8> {
    format!(
        "{{\"status\":0,\"type\":\"A\",\"msg\":\"OK\",\"data\":{{\"serverTime\":{},\"isHoliday\":false}}}}",
        server_time
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_time_bytes_match_legacy() {
        let expected = "{\"status\":0,\"msg\":\"OK\",\"data\":{\"serverTime\":1700000000,\"isHoliday\":false}}";
        assert_eq!(server_time_body(1_700_000_000), expected.as_bytes().to_vec());

        let expected_auth = "{\"status\":0,\"type\":\"A\",\"msg\":\"OK\",\"data\":{\"serverTime\":1700000000,\"isHoliday\":false}}";
        assert_eq!(server_time_body_auth(1_700_000_000), expected_auth.as_bytes().to_vec());
    }
}
