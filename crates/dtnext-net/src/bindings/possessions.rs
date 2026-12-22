pub(crate) mod inventory {
    use dtnext_contract::request;
    use dtnext_shard::player_ops;

    use super::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_rules::ReslockKind;

    crate::bindings::forward_commands! {
        inventory;
        [player_ops::inventory] {
            get_char_gacha_voucher_detail as DepotCharGachaInfo,
            get_material_voucher_detail as DepotMaterialInfo, voucher_gacha as DepotVoucherGacha,
            use_char_gacha_voucher as DepotUseCharVoucher,
            use_material_voucher as DepotUseMaterialVoucher,
            use_option_voucher as DepotUseOptionVoucher,
        }
    }

    crate::bindings::player_commands! {
        reslock_lock_inventory(req: request::ReslockLockInventoryRequest) =>
            player_ops::inventory::Reslock {
                kind: ReslockKind::LockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
            };
        reslock_unlock_inventory(req: request::ReslockUnlockInventoryRequest) =>
            player_ops::inventory::Reslock {
                kind: ReslockKind::UnlockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
            };
        reslock_lock_consumable(req: request::ReslockLockConsumableRequest) =>
            player_ops::inventory::Reslock {
                kind: ReslockKind::LockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
            };
        reslock_unlock_consumable(req: request::ReslockUnlockConsumableRequest) =>
            player_ops::inventory::Reslock {
                kind: ReslockKind::UnlockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
            };
        get_voucher_detail(request::GetVoucherDetailRequest => player_ops::inventory::DepotVoucherDetail { item_id });
        use_full_potential_item(request::UseFullPotentialItemRequest =>
            player_ops::inventory::DepotUseFullPotential { item_id, char_inst_id });
    }
}

pub(crate) mod mail {
    use dtnext_contract::request;
    use dtnext_shard::player_ops;

    use super::PlayerResponse;
    use crate::server::bad_request;
    use crate::server::PostContext;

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
        receive_mail(req: request::ReceiveMailRequest) prepare {
            let Ok(mail_type) = mail_type_text(req.mail_type) else {
                return bad_request();
            };
        } => player_ops::mail::MailReceive {
            mail_id: req.mail_id,
            mail_type,
        };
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
}
