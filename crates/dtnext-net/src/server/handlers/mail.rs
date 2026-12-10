use super::*;
use dtnext_contract::handler::Mail as Handler;
use dtnext_shard::player_ops;

pub(super) async fn dispatch(handler: Handler, ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::GetMetaInfoList => {
            let Some(_req) = dtnext_contract::request::GetMetaInfoListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mail::MailMeta {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ListMailBox => {
            let Some(req) = dtnext_contract::request::ListMailBoxRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mail::MailList {
                mail_ids: req.mail_id_list.unwrap_or_default(),
                sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
                survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReceiveMail => {
            let Some(req) = dtnext_contract::request::ReceiveMailRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let Ok(mail_type) = mail_type_text(&req.mail_type) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, now, player_ops::mail::MailReceive {
                mail_id: req.mail_id,
                mail_type,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReceiveAllMail => {
            let Some(req) = dtnext_contract::request::ReceiveAllMailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mail::MailReceiveAll {
                mail_ids: req.mail_id_list.unwrap_or_default(),
                sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
                survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RemoveAllReceivedMail => {
            let Some(req) =
                dtnext_contract::request::RemoveAllRecievedMailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::mail::MailRemoveAll {
                mail_ids: req.mail_id_list.unwrap_or_default(),
                sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
                survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MailCollectionGetList => {
            let Some(_req) =
                dtnext_contract::request::MailCollectionGetListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::mail::MailCollectionSnapshot {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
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
