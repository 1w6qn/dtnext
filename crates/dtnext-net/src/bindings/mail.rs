use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use crate::server::bad_request;

pub(crate) async fn get_meta_info_list(
    ctx: PostContext<'_>,
    _req: request::GetMetaInfoListRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::mail::MailMeta {}).await
}

pub(crate) async fn list_mail_box(
    ctx: PostContext<'_>,
    req: request::ListMailBoxRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mail::MailList {
            mail_ids: req.mail_id_list.unwrap_or_default(),
            sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
            survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn receive_mail(
    ctx: PostContext<'_>,
    req: request::ReceiveMailRequest,
) -> PlayerResponse {
    let Ok(mail_type) = mail_type_text(&req.mail_type) else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::mail::MailReceive {
            mail_id: req.mail_id,
            mail_type,
        })
        .await
}

pub(crate) async fn receive_all_mail(
    ctx: PostContext<'_>,
    req: request::ReceiveAllMailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mail::MailReceiveAll {
            mail_ids: req.mail_id_list.unwrap_or_default(),
            sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
            survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn remove_all_received_mail(
    ctx: PostContext<'_>,
    req: request::RemoveAllRecievedMailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mail::MailRemoveAll {
            mail_ids: req.mail_id_list.unwrap_or_default(),
            sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
            survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn mail_collection_get_list(
    ctx: PostContext<'_>,
    _req: request::MailCollectionGetListRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::mail::MailCollectionSnapshot {})
        .await
}

/// 邮件请求里的 type 字段（枚举名或序号；null / 缺省视为不限制类型）。
fn mail_type_text(value: &serde_json::Value) -> Result<Option<String>, ()> {
    if value.is_null() {
        return Ok(None);
    }
    let text = match value {
        serde_json::Value::String(text) => text.trim().to_owned(),
        serde_json::Value::Number(num) => num.as_i64().ok_or(())?.to_string(),
        _ => return Err(()),
    };
    let name = match text.as_str() {
        "0" | "FROM_PERSON" => "FROM_PERSON",
        "1" | "FROM_SYSTEM" => "FROM_SYSTEM",
        "2" | "SURVEY" => "SURVEY",
        _ => return Err(()),
    };
    Ok(Some(name.to_owned()))
}
