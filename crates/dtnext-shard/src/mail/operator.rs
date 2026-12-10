use super::next_mail_id;
use crate::ShardWorker;
use dtnext_core::operations::mail::{MailError, MailOperation};
use dtnext_rules::mail::{MailItem, MailReward, MailTemplate, TYPE_FROM_SYSTEM};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const MAIL_PAGE: usize = 20;
const MAX_INBOX: usize = 1000;

fn owner_key(uid: &str, id: i64) -> String {
    format!("ops-mail-owner:{id}:{uid}")
}

fn storage(error: impl std::fmt::Debug) -> MailError {
    tracing::warn!(?error, "operator mailbox storage failed");
    MailError::Unavailable
}

impl ShardWorker {
    pub(crate) fn control_operator_mail(
        &mut self,
        uid: &str,
        now: i64,
        op: MailOperation,
        request_id: &str,
    ) -> Result<Value, MailError> {
        if uid.trim().is_empty()
            || uid.chars().count() > 64
            || uid.chars().any(char::is_control)
            || matches!(uid, "seq" | "imported")
        {
            return Err(MailError::Invalid("目标 UID 无效"));
        }
        if self.store.is_none() {
            return Err(MailError::Unavailable);
        }
        if !self.known_player(uid).map_err(storage)? {
            return Err(MailError::MissingPlayer);
        }
        if let MailOperation::List { offset } = op {
            let list = self.mail_row(uid).map_err(storage)?.unwrap_or_default();
            let total = list.len();
            let entries: Vec<_> = list
                .iter()
                .rev()
                .skip(offset)
                .take(MAIL_PAGE)
                .map(|mail| {
                    let managed = self.operator_mail_owned(uid, mail.mail_id)?;
                    Ok(json!({
                        "editable": managed && mail.receive_at == -1 && !mail.expired(now),
                        "revocable": managed && mail.receive_at == -1,
                        "id": mail.mail_id, "from": mail.from, "subject": mail.subject,
                        "content": mail.content.chars().take(2000).collect::<String>(),
                        "createdAt": mail.create_at, "expiresAt": mail.expire_at,
                        "received": mail.receive_at > 0, "expired": mail.expired(now),
                        "items": mail.items.iter().take(20).map(|item| json!({
                            "id": item.id, "count": item.count, "kind": item.ty,
                        })).collect::<Vec<_>>(),
                    }))
                })
                .collect::<Result<_, MailError>>()?;
            return Ok(
                json!({"total": total, "offset": offset, "limit": MAIL_PAGE, "entries": entries}),
            );
        }
        if let MailOperation::Revoke { id } = op {
            let mut list = self.mail_row(uid).map_err(storage)?.unwrap_or_default();
            let index = self.operator_mail_target(uid, &list, id)?;
            list.remove(index);
            self.mail_save_delivery(uid, &list, None, None).map_err(storage)?;
            tracing::info!(uid, mail_id = id, request_id, "operator mail revoked");
            return Ok(json!({"id":id}));
        }
        let (draft, confirmation, replace_id) = match op {
            MailOperation::Preview(draft) => (draft, None, None),
            MailOperation::Send { draft, key, digest } => (draft, Some((key, digest)), None),
            MailOperation::Update { id, draft, key, digest } => (draft, Some((key, digest)), Some(id)),
            MailOperation::List { .. } | MailOperation::Revoke { .. } => unreachable!(),
        };
        let subject = draft.subject.trim();
        let content = draft.content.trim();
        if subject.is_empty()
            || subject.chars().count() > 80
            || subject.chars().any(char::is_control)
            || content.chars().count() > 2000
            || content
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
            || !(1..=90).contains(&draft.expire_days)
            || draft.items.len() > 10
            || (content.is_empty() && draft.items.is_empty())
        {
            return Err(MailError::Invalid(
                "请填写有效标题、正文或附件；有效期为 1 至 90 天，附件最多 10 项",
            ));
        }
        let mut rewards = Vec::with_capacity(draft.items.len());
        let mut entries = Vec::with_capacity(draft.items.len());
        let mut ids = HashSet::new();
        for item in &draft.items {
            if item.id.is_empty()
                || item.id.len() > 100
                || !(1..=1_000_000).contains(&item.count)
                || !ids.insert(item.id.as_str())
            {
                return Err(MailError::Invalid(
                    "附件 ID 不得重复，数量须为 1 至 1000000",
                ));
            }
            let package = self
                .resources
                .package
                .as_deref()
                .ok_or(MailError::Unavailable)?;
            let row = package
                .record("item_table", "Items", &item.id)
                .ok_or(MailError::Invalid("当前内容包没有该附件物品"))?;
            let kind = row
                .i64("ItemType")
                .and_then(|value| package.enum_name("enum__Torappu_ItemType", value))
                .filter(|kind| {
                    matches!(
                        *kind,
                        "MATERIAL"
                            | "CARD_EXP"
                            | "GOLD"
                            | "DIAMOND_SHD"
                            | "TKT_RECRUIT"
                            | "TKT_INST_FIN"
                            | "TKT_GACHA"
                            | "TKT_GACHA_10"
                    )
                })
                .ok_or(MailError::Invalid("该类型不在定向补发范围内"))?;
            rewards.push(MailReward::new(&item.id, item.count, kind));
            entries.push(json!({"id":item.id, "name":row.str("Name").unwrap_or_default(), "kind":kind, "count":item.count}));
        }
        let draft_json = json!({"uid":uid, "subject":subject, "content":content, "expireDays":draft.expire_days, "items":entries});
        let digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&draft_json).map_err(storage)?)
        );
        let Some((key, confirmed)) = confirmation else {
            return Ok(json!({"draft": draft_json, "digest":digest}));
        };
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
                || confirmed != digest
            {
                return Err(MailError::Conflict("同一幂等键已用于不同邮件"));
            }
            return Ok(json!({"id":receipt["id"],"alreadySent":true}));
        }
        if confirmed != digest {
            return Err(MailError::Conflict("邮件与预览不一致，请重新预览"));
        }
        let mut next = self.mail_sequence().map_err(storage)?;
        let mut list = match self.mail_row(uid).map_err(storage)? {
            Some(list) => list,
            None => self.mail_prepare_seed(uid, now, &mut next).map_err(storage)?,
        };
        next = next.max(list.iter().map(|mail| mail.mail_id).max().unwrap_or(0));
        if let Some(old_id) = replace_id {
            let index = self.operator_mail_target(uid, &list, old_id)?;
            if list[index].expired(now) {
                return Err(MailError::Conflict("邮件已过期，无法编辑"));
            }
            // 旧客户端可能保有旧附件信息；换 ID 令旧领取请求失败，而非发放另一组附件。
            list.remove(index);
        } else if list.len() >= MAX_INBOX {
            return Err(MailError::Conflict("邮箱达到运营写入上限"));
        }
        let id = next_mail_id(&mut next).map_err(storage)?;
        let template = MailTemplate {
            mail_type: TYPE_FROM_SYSTEM.to_owned(),
            from: dtnext_rules::mail::RHODES_ISLAND_SENDER_ID.to_owned(),
            subject: subject.to_owned(),
            content: content.to_owned(),
            expire_days: draft.expire_days,
            items: rewards,
            ..Default::default()
        };
        list.push(MailItem::from_template(uid, id, &template, now));
        // 行、序号和发件回执同时落盘；发信不改玩家资产，领取继续走原事务。
        let receipt = json!({"id":id, "digest":digest, "createdAt":now, "requestId":request_id, "replacesId":replace_id});
        let receipt = (receipt_key, serde_json::to_vec(&receipt).map_err(storage)?);
        let owner = (owner_key(uid, id), b"1".to_vec());
        self.mail_save_delivery(uid, &list, Some(id), [receipt, owner]).map_err(storage)?;
        tracing::info!(
            uid,
            mail_id = id,
            ?replace_id,
            attachments = draft.items.len(),
            request_id,
            "operator mail sent"
        );
        Ok(json!({"id":id,"alreadySent":false}))
    }

    fn operator_mail_owned(&self, uid: &str, id: i64) -> Result<bool, MailError> {
        Ok(self.store.as_ref().ok_or(MailError::Unavailable)?
            .aux_get(&owner_key(uid, id)).map_err(storage)?.is_some())
    }

    fn operator_mail_target(&self, uid: &str, list: &[MailItem], id: i64) -> Result<usize, MailError> {
        if id <= 0 {
            return Err(MailError::Invalid("邮件编号无效"));
        }
        let index = list.iter().position(|mail| mail.mail_id == id)
            .ok_or(MailError::Conflict("邮件已更新或删除，请刷新后重试"))?;
        if list[index].receive_at != -1 || !self.operator_mail_owned(uid, id)? {
            return Err(MailError::Conflict("仅可操作尚未领取的运营邮件"));
        }
        Ok(index)
    }
}
