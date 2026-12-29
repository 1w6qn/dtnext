use super::protocol::{ApiError, Reply};
use super::AdminRequest;
use crate::backend::{Backend, ControlError, ControlReply, SaveImport, SaveImportError, SaveImportMode};
use dtnext_ops::backup::BackupError;
use dtnext_ops::building::FastForwardError;
use dtnext_ops::building_room::EditError as RoomError;
use dtnext_ops::earned_progress::Error as EarnedError;
use dtnext_ops::gold::GoldError;
use dtnext_ops::mail::MailError;
use dtnext_ops::save_edit::EditError as SaveEditError;
use dtnext_ops::squad::EditError as SquadError;
use dtnext_ops::stronghold::Error as RoomCommandError;
use dtnext_ops::stronghold::SaveError as StrongholdSaveError;
use hyper::StatusCode;
use serde::Serialize;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) fn receipt<T: Serialize, E>(&self, result: ControlReply<Result<T, E>>) -> Reply
    where
        ApiError: From<E>,
    {
        self.ok(result??)
    }

    pub(super) fn import_receipt(
        &self,
        uid: &str,
        mode: SaveImportMode,
        result: Result<SaveImport, SaveImportError>,
    ) -> Reply {
        #[derive(Serialize)]
        struct ImportReceipt<'a> {
            uid: &'a str,
            #[serde(flatten)]
            imported: SaveImport,
            applied: bool,
        }
        let imported = result.map_err(|err| match err {
            SaveImportError::Invalid(message) => ApiError::invalid_param(message),
            SaveImportError::Conflict(message) => conflict("ADMIN_SAVE_CONFLICT", message),
            SaveImportError::OutcomeUnknown => {
                tracing::error!(uid, "admin import save outcome unknown");
                unavailable(
                    "ADMIN_SAVE_OUTCOME_UNKNOWN",
                    "存档导入结果未确认，请勿重复覆盖。请在分片恢复后核对存档",
                )
            }
            SaveImportError::Unavailable(err) => {
                tracing::warn!(uid, error = %err, "admin import save failed");
                ApiError::shard_unavailable()
            }
        })?;
        self.ok(ImportReceipt {
            uid,
            imported,
            applied: mode != SaveImportMode::Preview,
        })
    }
}

fn conflict(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn unavailable(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, code, message)
}

macro_rules! command_errors {
    ($error:ident { $($arms:tt)* }) => {
        impl From<$error> for ApiError {
            fn from(error: $error) -> Self {
                use $error::*;
                match error { $($arms)* }
            }
        }
    };
}

command_errors!(ControlError {
    Unavailable => ApiError::shard_unavailable(),
    NotAdmitted => unavailable(
        "ADMIN_WRITE_NOT_SENT",
        "写入未提交，控制通道暂不可用。",
    ),
    OutcomeUnknown => unavailable(
        "ADMIN_WRITE_OUTCOME_UNKNOWN",
        "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。",
    ),
});

command_errors!(FastForwardError {
    Invalid => ApiError::invalid_param(
        "deltaTime 必须为 1–86400 整数秒，expectedSerial 必须为非负整数",
    ),
    Missing => ApiError::not_found("目标玩家或基建存档不存在"),
    Conflict => conflict(
        "ADMIN_BUILDING_FAST_FORWARD_CONFLICT",
        "快进序号或基建时钟已变化；请核对是否已提交，不要直接重发",
    ),
    Unavailable => unavailable(
        "ADMIN_BUILDING_FAST_FORWARD_UNAVAILABLE",
        "快进未确认；用原序号重试不会重复快进",
    ),
});

command_errors!(BackupError {
    Invalid(message) => ApiError::invalid_param(message),
    Missing(message) => ApiError::not_found(message),
    Conflict(message) => conflict("ADMIN_BACKUP_CONFLICT", message),
    Storage => unavailable(
        "ADMIN_BACKUP_UNAVAILABLE",
        "存档备份暂不可用；请刷新列表和存档状态",
    ),
});

command_errors!(MailError {
    Invalid(message) => ApiError::invalid_param(message),
    MissingPlayer => ApiError::not_found("目标玩家不存在"),
    Conflict(message) => conflict("ADMIN_MAIL_CONFLICT", message),
    Unavailable => unavailable(
        "ADMIN_MAIL_UNAVAILABLE",
        "邮箱暂不可用；发送失败时请用同一预览重试",
    ),
});

command_errors!(SaveEditError {
    Invalid(message) => ApiError::invalid_param(message),
    Missing => ApiError::not_found("玩家或存档分区不存在"),
    Conflict => conflict("ADMIN_SAVE_CONFLICT", "存档分区已变更，请重新读取后再编辑"),
    Storage => unavailable(
        "ADMIN_SAVE_UNAVAILABLE",
        "存档暂不可用，请重新读取并核对分区内容",
    ),
});

command_errors!(EarnedError {
    Missing => ApiError::not_found("当前本机玩家不存在"),
    Conflict => conflict("ADMIN_EARNED_STALE", "存档已更新，请重新预览"),
    Unavailable => unavailable(
        "ADMIN_EARNED_UNAVAILABLE",
        "未能确认结算，请先读取存档结果，不要重复提交",
    ),
});

command_errors!(SquadError {
    Missing => ApiError::not_found("玩家或编队不存在"),
    Conflict => conflict("ADMIN_SQUAD_STALE", "编队已变更，请重新加载后再编辑"),
    Invalid => ApiError::invalid_param("编队槽位无效，或包含重复、未拥有的干员"),
    Unavailable => unavailable("ADMIN_SQUAD_UNAVAILABLE", "未能保存编队，请重新加载后核对"),
});

command_errors!(StrongholdSaveError {
    Missing => ApiError::not_found("未找到玩家存档"),
    Invalid => ApiError::invalid_param("字段或数值不受支持"),
    Rejected(reason) => ApiError::invalid_param(reason),
    Busy => conflict(
        "ADMIN_STRONGHOLD_BUSY",
        "请结束现有模拟、结算或协作房间后再修改",
    ),
    Stale => conflict(
        "ADMIN_STRONGHOLD_STALE",
        "赛季、字段或原值已变化，请刷新后再试",
    ),
    Unavailable => unavailable("ADMIN_STRONGHOLD_UNAVAILABLE", "卫戍协议存档暂不可用"),
});

command_errors!(RoomError {
    Missing => ApiError::not_found("玩家尚未建立基建"),
    Invalid => ApiError::invalid_param("当前房间不支持此操作"),
    Conflict => conflict("ADMIN_ROOM_STALE", "房间已变更，请刷新后再试"),
    Rejected => conflict(
        "ADMIN_ROOM_REJECTED",
        "操作未生效，请核对施工时间、前置条件、建材、电力、进驻和待收取产物",
    ),
    Unavailable => unavailable("ADMIN_ROOM_UNAVAILABLE", "基建服务暂不可用，请刷新核对"),
});

command_errors!(RoomCommandError {
    Missing => ApiError::not_found("Stronghold room not found"),
    StaleRevision => conflict(
        "ADMIN_STRONGHOLD_STALE_REVISION",
        "room changed; inspect it again",
    ),
    Active => conflict(
        "ADMIN_STRONGHOLD_ACTIVE",
        "room is beyond matchmaking; explicit active-room confirmation is required",
    ),
    Invalid => ApiError::invalid_param("invalid Stronghold admin request"),
    Unavailable => unavailable(
        "ADMIN_STRONGHOLD_UNAVAILABLE",
        "room store unavailable or result uncertain; inspect before retry",
    ),
});

command_errors!(GoldError {
    Invalid => ApiError::invalid_param("无效的余额或玩家存档"),
    Missing => ApiError::not_found("目标玩家不存在"),
    Conflict => conflict(
        "ADMIN_GOLD_CONFLICT",
        "当前余额已变更，请重新授权并预览",
    ),
    Storage => ApiError::shard_unavailable(),
});
