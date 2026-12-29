use super::{AdminRequest, Reply};
use crate::backend::{Backend, SaveImportMode};
use crate::http::params::Query;
use crate::http::protocol::{parse_input, read_body, ApiError};
use hyper::body::Incoming;

const SAVE_BODY_LIMIT: usize = 8 * 1024 * 1024;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn import_save(&self, uid: &str, incoming: Incoming) -> Reply {
        self.authorize_write()?;
        let mode = import_mode(&self.query)?;
        let body = read_body(self.headers, incoming, SAVE_BODY_LIMIT).await?;
        let result = self.state.ctx.backend.import_save(uid, body, mode).await;
        self.import_receipt(uid, mode, result)
    }

    pub(super) async fn edit_save(&self, uid: &str, key: &str, incoming: Incoming) -> Reply {
        let (_, incoming) = self.authorize_read_or_write(incoming)?;
        let edit = if let Some(incoming) = incoming {
            let body = read_body(self.headers, incoming, SAVE_BODY_LIMIT).await?;
            Some(parse_input(
                &body,
                "存档编辑需要分区内容、原版本和提交标记",
            )?)
        } else {
            None
        };
        let ctx = &self.state.ctx;
        let reply = ctx
            .backend
            .edit_save(uid, ctx.clock.server_time_seconds(), key, edit, self.rid)
            .await;
        self.receipt(reply)
    }
}

fn import_mode(query: &Query<'_>) -> Result<SaveImportMode, ApiError> {
    match query.get("mode") {
        Some("preview") => Ok(SaveImportMode::Preview),
        Some("create") => Ok(SaveImportMode::Create),
        Some("replace") => match query.get("guard") {
            Some(guard) => SaveImportMode::guarded_replace(guard)
                .ok_or_else(|| ApiError::invalid_param("存档预览凭据无效")),
            None => Ok(SaveImportMode::Replace),
        },
        _ => Err(ApiError::invalid_param(
            "mode 必须为 preview、create 或 replace",
        )),
    }
}
