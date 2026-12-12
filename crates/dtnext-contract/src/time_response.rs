//! 两条 server_time 路由共享时间来源，编码时须保留各自的外层字段和顺序。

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
