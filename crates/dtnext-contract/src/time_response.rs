//! 协议响应构造（M0：server_time）。
//!
//! 响应体必须与旧实现逐字节一致：
//! - 根/game 路由: {"status":0,"msg":"OK","data":{"serverTime":<n>,"isHoliday":false}}
//! - auth 路由:    {"status":0,"type":"A","msg":"OK","data":{...}}
//!
//! 两条路由共享时间来源，但有不同的外层字段；保留既有字段顺序。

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
