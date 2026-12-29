use dtnext_shard::player_ops::mail;

use crate::server::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};

crate::server::bindings::forward_commands! {
    mail => [mail] {
        receive_mail(req) prepare {
            let Ok(mail_type) = mail_type_text(req.mail_type) else {
                return bad_request();
            };
        } => mail::MailReceive { mail_id: req.mail_id, mail_type };
    };
    [mail] {
        get_meta_info_list as MailMeta,
        list_mail_box as MailList,
        receive_all_mail as MailReceiveAll,
        remove_all_received_mail as MailRemoveAll,
        mail_collection_get_list as MailCollectionSnapshot,
    }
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
