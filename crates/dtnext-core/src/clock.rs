use std::time::{SystemTime, UNIX_EPOCH};

/// 业务时钟。
///
/// 服务端可见时间统一从这里取；frozen 用于单测/回放（旧实现用 VIRTUAL_TIME 冻结）。
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    frozen: Option<i64>,
}

impl Clock {
    pub fn new(frozen: Option<i64>) -> Self {
        Self { frozen }
    }

    /// 当前服务端时间（Unix 秒）。
    pub fn server_time_seconds(&self) -> i64 {
        match self.frozen {
            Some(v) => v,
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        }
    }
}

