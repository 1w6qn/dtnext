//! reactor 侧状态（M0）：账号凭据 + 分片路由。
//!
//! 玩家状态与重响应编码已迁到 dtnext-shard；reactor 只做鉴权、路由与写回。

use dtnext_shard::{ShardHandle, ShardRouter};

pub struct ServerState {
    pub uid: String,
    pub secret: String,
    pub major_version: String,
    router: ShardRouter,
}

impl ServerState {
    pub fn new(uid: String, secret: String, major_version: String, router: ShardRouter) -> Self {
        Self {
            uid,
            secret,
            major_version,
            router,
        }
    }

    /// 登录响应体（失败只返回 result 3，与旧实现一致）。
    pub fn login_body(&self, token: &str) -> String {
        if token.trim().is_empty() {
            return r#"{"result":3}"#.to_string();
        }
        format!(
            r#"{{"result":0,"uid":"{}","secret":"{}","serviceLicenseVersion":0,"majorVersion":"{}"}}"#,
            self.uid, self.secret, self.major_version
        )
    }

    pub fn check_auth(&self, uid: Option<&str>, secret: Option<&str>) -> bool {
        matches!(uid, Some(v) if v == self.uid) && matches!(secret, Some(v) if v == self.secret)
    }

    pub fn handle_for(&self, uid: &str) -> &ShardHandle {
        self.router.handle_for(uid)
    }

    pub fn shard_count(&self) -> usize {
        self.router.len()
    }
}
