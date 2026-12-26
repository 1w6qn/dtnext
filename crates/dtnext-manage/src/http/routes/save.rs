use super::{AdminRequest, Reply};
use crate::backend::{Backend, SaveImportMode};
use crate::http::access::require_read;
use crate::http::commands;
use crate::http::protocol::{parse_input, query_param, read_body, ApiError};
use hyper::body::Incoming;

const SAVE_BODY_LIMIT: usize = 8 * 1024 * 1024;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn import_save(&self, uid: &str, incoming: Incoming) -> Reply {
        self.authorize_write()?;
        let mode = import_mode(self.query)?;
        let body = read_body(self.headers, incoming, SAVE_BODY_LIMIT).await?;
        let result = self.state.ctx.backend.import_save(uid, body, mode).await;
        commands::import_save(self.rid, uid, mode, result)
    }

    pub(super) async fn edit_save(&self, uid: &str, key: &str, incoming: Incoming) -> Reply {
        let edit = if self.is_read() {
            require_read(self.state, self.headers)?;
            None
        } else {
            self.authorize_write()?;
            let body = read_body(self.headers, incoming, SAVE_BODY_LIMIT).await?;
            Some(parse_input(
                &body,
                "存档编辑需要分区内容、原版本和提交标记",
            )?)
        };
        let ctx = &self.state.ctx;
        let reply = ctx
            .backend
            .edit_save(uid, ctx.clock.server_time_seconds(), key, edit, self.rid)
            .await;
        commands::reply(self.rid, reply)
    }
}

fn import_mode(query: &str) -> Result<SaveImportMode, ApiError> {
    match query_param(query, "mode").as_deref() {
        Some("preview") => Ok(SaveImportMode::Preview),
        Some("create") => Ok(SaveImportMode::Create),
        Some("replace") => match query_param(query, "guard") {
            Some(guard) => SaveImportMode::guarded_replace(&guard)
                .ok_or_else(|| ApiError::invalid_param("存档预览凭据无效")),
            None => Ok(SaveImportMode::Replace),
        },
        _ => Err(ApiError::invalid_param(
            "mode 必须为 preview、create 或 replace",
        )),
    }
}
