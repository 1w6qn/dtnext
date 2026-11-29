//! Login-time informational push. The release mark is build/distribution metadata, not a user identifier.
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use dtnext_store::Store;
use serde::Deserialize;
use std::path::Path;

const KEY: &str = "system/server-notice.json";
const PROJECT_NOTICE: &str = "DoctorateNext 为非营利社区项目，由项目维护者免费提供。购买前请核验来源，勿信冒充官方的收费服务。项目代码采用 GPL-3.0-or-later；第三方资源不在本项目授权范围内。";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Notice {
    title: String,
    content: String,
    distribution_id: String,
}

impl Default for Notice {
    fn default() -> Self {
        Self {
            title: "DoctorateNext 社区版".into(),
            content: "这是社区维护的游戏服务，并非游戏官方服务。".into(),
            distribution_id: "dtn-community".into(),
        }
    }
}

fn parse(bytes: &[u8]) -> Result<Notice> {
    ensure!(bytes.len() <= 8192, "serverNotice 配置不能超过 8 KiB");
    let notice: Notice = serde_json::from_slice(bytes)?;
    let plain = |s: &str, limit: usize, multiline: bool| {
        !s.trim().is_empty()
            && s.len() <= limit
            && !s.contains(['<', '>'])
            && !s.chars().any(|c| c.is_control() && !(multiline && c == '\n'))
    };
    ensure!(plain(&notice.title, 144, false), "serverNotice 标题须为非空纯文本（至多 144 字节）");
    ensure!(plain(&notice.content, 3072, true), "serverNotice 正文须为非空纯文本（至多 3072 字节）");
    ensure!(
        (1..=40).contains(&notice.distribution_id.len())
            && notice.distribution_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "distributionId 须为 1 到 40 位 ASCII 字母、数字、连字符或下划线"
    );
    Ok(notice)
}

pub fn import_server_notice(store: &Store, path: &Path) -> Result<bool> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err).context("读取登录公告配置"),
    };
    parse(&bytes).context("解析登录公告配置")?;
    if store.config_get(KEY)?.as_deref() == Some(bytes.as_slice()) {
        return Ok(false);
    }
    store.config_set(KEY, &bytes)?;
    Ok(true)
}

pub(super) fn load(store: Option<&Store>) -> Result<Bytes> {
    let saved = match store {
        Some(store) => store.config_get(KEY)?,
        None => None,
    };
    let notice = match saved {
        Some(bytes) => parse(&bytes).context("读取已导入的登录公告")?,
        None => Notice::default(),
    };
    let release = notice.distribution_id;
    tracing::info!(distribution_id = %release, "DoctorateNext community distribution");
    let content = format!(
        "{}\n\n{}\n发行标识：{}",
        notice.content.trim(), PROJECT_NOTICE, release
    );
    let value = serde_json::json!([{"path":"serverNotice","payload":{"title":notice.title.trim(),"content":content}}]);
    Ok(serde_json::to_vec(&value)?.into())
}
