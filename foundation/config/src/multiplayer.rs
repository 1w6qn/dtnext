use serde::Deserialize;

/// 2021 罗德岛防御协议的服务端运营开关。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MultiplayPolicy {
    pub close: bool,
    pub match_close: bool,
    /// 按账号配置停用组队的截止时间（Unix 秒）。
    pub forbidden_until: std::collections::BTreeMap<String, i64>,
    /// 非空时在该专用目录保存最近的客户端诊断包。
    pub client_log_dir: Option<std::path::PathBuf>,
}

impl MultiplayPolicy {
    pub fn forbidden_for(&self, uid: &str, now: i64) -> i64 {
        self.forbidden_until
            .get(uid)
            .copied()
            .filter(|until| *until > now)
            .unwrap_or(0)
    }
}
