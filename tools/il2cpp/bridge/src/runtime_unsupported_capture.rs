//! PC-native capture adapters have no Android implementation. Lua-level HTTP
//! monitoring remains available; unsupported native coverage is never hidden.
use anyhow::{bail, Result};
use serde_json::{json, Value};
pub fn status() -> Value {
    json!({"supported":false,"enabled":false,"installed":false,"complete":false,
        "pending":0,"adapters":[],"reason":"This PC native capture adapter is unavailable on Android; Lua HTTP monitoring is available."})
}
pub fn start(_: Value) -> Result<Value> {
    bail!("Android 不支持此 PC 原生抓包适配器")
}
pub fn stop() -> Result<Value> {
    Ok(status())
}
pub fn clear_pending() {}
pub fn drain() {}
pub fn dispatch(action: &str, payload: Value) -> Result<Value> {
    match action {
        "status" => Ok(status()),
        "stop" => stop(),
        "start" => start(payload),
        _ => bail!("未知原生采集命令：{action}"),
    }
}
