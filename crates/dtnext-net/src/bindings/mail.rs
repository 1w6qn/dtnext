use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use crate::server::bad_request;

crate::bindings::player_commands! {
    get_meta_info_list(_: request::GetMetaInfoListRequest) =>
        player_ops::mail::MailMeta {};
    list_mail_box(req: request::ListMailBoxRequest) =>
        player_ops::mail::MailList {
            mail_ids: req.mail_id_list.unwrap_or_default(),
            sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
            survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
        };
    receive_all_mail(req: request::ReceiveAllMailRequest) =>
        player_ops::mail::MailReceiveAll {
            mail_ids: req.mail_id_list.unwrap_or_default(),
            sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
            survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
        };
    remove_all_received_mail(req: request::RemoveAllRecievedMailRequest) =>
        player_ops::mail::MailRemoveAll {
            mail_ids: req.mail_id_list.unwrap_or_default(),
            sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
            survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
        };
    mail_collection_get_list(_: request::MailCollectionGetListRequest) =>
        player_ops::mail::MailCollectionSnapshot {};
}

pub(crate) async fn receive_mail(
    ctx: PostContext<'_>,
    req: request::ReceiveMailRequest,
) -> PlayerResponse {
    let Ok(mail_type) = mail_type_text(req.mail_type) else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::mail::MailReceive {
            mail_id: req.mail_id,
            mail_type,
        })
        .await
}

fn mail_type_text(value: serde_json::Value) -> Result<Option<String>, ()> {
    use dtnext_rules::mail::{TYPE_FROM_PERSON, TYPE_FROM_SYSTEM, TYPE_SURVEY};
    use serde_json::Value;

    let text = match value {
        Value::Null => return Ok(None),
        Value::String(text) => text,
        Value::Number(num) => num.as_i64().ok_or(())?.to_string(),
        _ => return Err(()),
    };
    let name = match text.trim() {
        "0" | TYPE_FROM_PERSON => TYPE_FROM_PERSON,
        "1" | TYPE_FROM_SYSTEM => TYPE_FROM_SYSTEM,
        "2" | TYPE_SURVEY => TYPE_SURVEY,
        _ => return Err(()),
    };
    Ok(Some(name.to_owned()))
}
