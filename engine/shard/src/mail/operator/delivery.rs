use super::*;

impl ShardWorker {
    pub(super) fn deliver_operator_mail(
        &mut self,
        uid: &str,
        now: i64,
        request_id: &str,
        draft: &MailDraft,
        confirmation: Confirmation,
    ) -> MailResult {
        let mail = self.prepare_operator_mail(uid, now, draft)?;
        let Confirmation {
            key,
            digest: confirmed,
            replace_id,
        } = confirmation;
        if key.len() != 32
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        {
            return Err(MailError::Invalid("幂等键必须为 32 位小写十六进制"));
        }
        let receipt_key = format!("ops-mail:{key}:{uid}");
        let store = self.store.as_ref().ok_or(MailError::Unavailable)?;
        if let Some(bytes) = store.aux_get(&receipt_key).map_err(storage)? {
            let receipt: Value = dtnext_json::from_slice(&bytes).map_err(storage)?;
            if receipt["digest"].as_str() != Some(confirmed.as_str())
                || receipt["replacesId"].as_i64() != replace_id
                || confirmed != mail.digest
            {
                return Err(MailError::Conflict("同一幂等键已用于不同邮件"));
            }
            return Ok(json!({"id":receipt["id"],"alreadySent":true}));
        }
        if confirmed != mail.digest {
            return Err(MailError::Conflict("邮件与预览不一致，请重新预览"));
        }
        self.save_operator_mail(uid, now, request_id, mail, replace_id, receipt_key)
    }

    fn save_operator_mail(
        &mut self,
        uid: &str,
        now: i64,
        request_id: &str,
        mail: PreparedMail,
        replace_id: Option<i64>,
        receipt_key: String,
    ) -> MailResult {
        let PreparedMail {
            template, digest, ..
        } = mail;
        let mut next = self.mail_sequence().map_err(storage)?;
        let mut list = match self.mail_row(uid).map_err(storage)? {
            Some(list) => list,
            None => self
                .mail_prepare_seed(uid, now, &mut next)
                .map_err(storage)?,
        };
        next = next.max(list.iter().map(|mail| mail.mail_id).max().unwrap_or(0));
        if let Some(old_id) = replace_id {
            let index = self.operator_mail_target(uid, &list, old_id)?;
            if list[index].expired(now) {
                return Err(MailError::Conflict("邮件已过期，无法编辑"));
            }
            // 旧客户端可能保有旧附件信息。改用新 ID 让旧领取请求失效。
            list.remove(index);
        } else if list.len() >= MAX_INBOX {
            return Err(MailError::Conflict("邮箱达到运营写入上限"));
        }
        let id = next_mail_id(&mut next).map_err(storage)?;
        list.push(MailItem::from_template(uid, id, &template, now));
        // 行、序号和发件回执同时落盘。领取时再通过原事务更新玩家资产。
        let receipt = json!({"id":id, "digest":digest, "createdAt":now, "requestId":request_id, "replacesId":replace_id});
        let receipt = (receipt_key, serde_json::to_vec(&receipt).map_err(storage)?);
        let owner = (owner_key(uid, id), b"1".to_vec());
        self.mail_save_delivery(uid, &list, Some(id), [receipt, owner])
            .map_err(storage)?;
        tracing::info!(
            uid,
            mail_id = id,
            ?replace_id,
            attachments = template.items.len(),
            request_id,
            "operator mail sent"
        );
        Ok(json!({"id":id,"alreadySent":false}))
    }
}
