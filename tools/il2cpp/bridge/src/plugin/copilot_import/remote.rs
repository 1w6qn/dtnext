use super::input::parse_json;
use super::*;

#[cfg(not(windows))]
pub(super) fn search(_stage: &str) -> Result<Value> {
    bail!("在线作业检索仅在 Windows 客户端可用");
}

#[cfg(windows)]
pub(super) fn search(stage: &str) -> Result<Value> {
    const LIMIT: usize = 32;
    let bytes = windows_http::get(
        API_HOST,
        &format!(
            "/copilot/query?page=1&limit={LIMIT}&desc=true&orderBy=views&levelKeyword={stage}"
        ),
    )?;
    let value = parse_json(&bytes)?;
    if value["status_code"] != 200 {
        bail!("PRTS Plus 作业检索未成功");
    }
    let rows = value["data"]["data"]
        .as_array()
        .context("作业站检索结果格式已变化")?;
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for row in rows.iter().take(LIMIT) {
        if row["available"].as_bool() != Some(true)
            || row["status"].as_str() != Some("PUBLIC")
            || row["type"].as_str() != Some("PRTS")
        {
            continue;
        }
        if let Some(id) = row["id"]
            .as_u64()
            .filter(|id| *id > 0 && *id <= i32::MAX as u64)
        {
            if seen.insert(id) {
                ids.push(id);
            }
        }
    }
    Ok(json!({"ids":ids}))
}

#[cfg(not(windows))]
pub(super) fn download(_id: u32) -> Result<Vec<u8>> {
    bail!("在线 MAA 作业下载仅在 Windows 客户端可用，请导入 JSON 文件");
}

#[cfg(windows)]
pub(super) fn download(id: u32) -> Result<Vec<u8>> {
    windows_http::get(API_HOST, &format!("/copilot/get/{id}"))
}
