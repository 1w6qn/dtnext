use super::protocol::{json_ok, ApiError};
use super::State;
use crate::backend::{Backend, SaveImportError, SaveImportMode};
use bytes::Bytes;
use dtnext_ops::backup::{BackupError, BackupOperation};
use dtnext_ops::mail::{MailError, MailOperation};
use http_body_util::Full;
use hyper::{Response, StatusCode};
use serde_json::json;

pub(super) async fn building_fast_forward<B: Backend>(
    state: &State<B>,
    uid: &str,
    edit: dtnext_ops::building::FastForward,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    use dtnext_ops::building::FastForwardError;
    let result = state
        .ctx
        .backend
        .building_fast_forward(uid, state.ctx.clock.server_time_seconds(), edit)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|err| match err {
            FastForwardError::Invalid => ApiError::invalid_param(
                "deltaTime 必须为 1–86400 整数秒，expectedSerial 必须为非负整数",
            ),
            FastForwardError::Missing => ApiError::not_found("目标玩家或基建存档不存在"),
            FastForwardError::Conflict => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_BUILDING_FAST_FORWARD_CONFLICT",
                "快进序号或基建时钟已变化；请核对是否已提交，不要直接重发",
            ),
            FastForwardError::Unavailable => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_BUILDING_FAST_FORWARD_UNAVAILABLE",
                "快进未确认；用原序号重试不会重复快进",
            ),
        })?;
    Ok(json_ok(rid, result))
}

pub(super) async fn operator_backup<B: Backend>(
    state: &State<B>,
    uid: &str,
    operation: BackupOperation,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let result = state
        .ctx
        .backend
        .operator_backup(uid, state.ctx.clock.server_time_seconds(), operation, rid)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|err| match err {
            BackupError::Invalid(message) => ApiError::invalid_param(message),
            BackupError::Missing(message) => ApiError::not_found(message),
            BackupError::Conflict(message) => {
                ApiError::new(StatusCode::CONFLICT, "ADMIN_BACKUP_CONFLICT", message)
            }
            BackupError::Storage => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_BACKUP_UNAVAILABLE",
                "存档备份暂不可用；请刷新列表和存档状态",
            ),
        })?;
    Ok(json_ok(rid, result))
}

pub(super) async fn operator_mail<B: Backend>(
    state: &State<B>,
    uid: &str,
    operation: MailOperation,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let result = state
        .ctx
        .backend
        .operator_mail(uid, state.ctx.clock.server_time_seconds(), operation, rid)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|err| match err {
            MailError::Invalid(message) => ApiError::invalid_param(message),
            MailError::MissingPlayer => ApiError::not_found("目标玩家不存在"),
            MailError::Conflict(message) => {
                ApiError::new(StatusCode::CONFLICT, "ADMIN_MAIL_CONFLICT", message)
            }
            MailError::Unavailable => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_MAIL_UNAVAILABLE",
                "邮箱暂不可用；发送失败时请用同一预览重试",
            ),
        })?;
    Ok(json_ok(rid, result))
}

pub(super) async fn import_save<B: Backend>(
    state: &State<B>,
    uid: &str,
    body: Bytes,
    mode: SaveImportMode,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let imported = state
        .ctx
        .backend
        .import_save(uid, body, mode)
        .await
        .map_err(|err| match err {
            SaveImportError::Invalid(message) => ApiError::invalid_param(message),
            SaveImportError::Conflict(message) => {
                ApiError::new(StatusCode::CONFLICT, "ADMIN_SAVE_CONFLICT", message)
            }
            SaveImportError::OutcomeUnknown => {
                tracing::error!(uid, "admin import save outcome unknown");
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "ADMIN_SAVE_OUTCOME_UNKNOWN",
                    "存档导入结果未确认，请勿重复覆盖。请在分片恢复后核对存档",
                )
            }
            SaveImportError::Unavailable(err) => {
                tracing::warn!(uid, error = %err, "admin import save failed");
                ApiError::shard_unavailable()
            }
        })?;
    Ok(json_ok(
        rid,
        json!({
            "uid": uid,
            "sourceUid": imported.source_uid,
            "nickname": imported.nickname,
            "level": imported.level,
            "existed": imported.existed,
            "origin": imported.origin,
            "guard": imported.guard,
            "preview": imported.preview,
            "applied": mode != SaveImportMode::Preview,
        }),
    ))
}
