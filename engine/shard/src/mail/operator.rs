mod delivery;
mod draft;

use super::{next_mail_id, system_sender};
use crate::ShardWorker;
use dtnext_ops::mail::{MailDraft, MailError, MailOperation, MailResult};
use dtnext_rules::mail::{MailItem, MailTemplate};
use serde_json::{json, Value};

struct PreparedMail {
    template: MailTemplate,
    preview: Value,
    digest: String,
}

struct Confirmation {
    key: String,
    digest: String,
    replace_id: Option<i64>,
}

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
    ) -> MailResult {
        if uid.trim().is_empty()
            || uid.chars().count() > 64
            || uid.chars().any(char::is_control)
            || uid == "imported"
        {
            return Err(MailError::Invalid("目标 UID 无效"));
        }
        if self.store.is_none() {
            return Err(MailError::Unavailable);
        }
        if !self.known_player(uid).map_err(storage)? {
            return Err(MailError::MissingPlayer);
        }

        match op {
            MailOperation::Templates => self.operator_mail_templates(),
            MailOperation::List { offset } => self.operator_mail_page(uid, now, offset),
            MailOperation::Revoke { id } => self.revoke_operator_mail(uid, id, request_id),
            MailOperation::Preview(draft) => {
                let mail = self.prepare_operator_mail(uid, now, &draft)?;
                Ok(json!({"draft":mail.preview, "digest":mail.digest}))
            }
            MailOperation::Send { draft, key, digest } => self.deliver_operator_mail(
                uid,
                now,
                request_id,
                &draft,
                Confirmation {
                    key,
                    digest,
                    replace_id: None,
                },
            ),
            MailOperation::Update {
                id,
                draft,
                key,
                digest,
            } => self.deliver_operator_mail(
                uid,
                now,
                request_id,
                &draft,
                Confirmation {
                    key,
                    digest,
                    replace_id: Some(id),
                },
            ),
        }
    }

    fn operator_mail_templates(&self) -> MailResult {
        let package = self
            .resources
            .package
            .as_deref()
            .ok_or(MailError::Unavailable)?;
        let rows = dtnext_rules::mail::manual_templates(package).map_err(storage)?;
        let archive = dtnext_rules::mail::archive_catalog(package).map_err(storage)?;
        Ok(json!({"archiveOpensAt":archive.opens_at,"entries":rows}))
    }

    fn operator_mail_page(&self, uid: &str, now: i64, offset: usize) -> MailResult {
        let list = self.mail_row(uid).map_err(storage)?.unwrap_or_default();
        let total = list.len();
        let entries: Vec<_> = list
                .iter()
                .rev()
                .skip(offset)
                .take(MAIL_PAGE)
                .map(|mail| {
                    let managed = self.operator_mail_owned(uid, mail.mail_id)?;
                    let claim = mail.has_attachment().then(|| {
                        match self.resources.package.as_deref().map(|p| mail.claim_deadline(Some(p))) {
                            Some(Ok(deadline)) => json!({
                                "deadline": deadline, "expired": deadline.is_some_and(|end| end <= now),
                            }),
                            Some(Err(_)) => json!({"error":"附件发放规则无效"}),
                            None => json!({"error":"未加载内容包，无法核对附件期限"}),
                        }
                    });
                    Ok(json!({
                        "editable": managed && mail.receive_at == -1 && !mail.expired(now),
                        "revocable": managed && mail.receive_at == -1,
                        "id": mail.mail_id, "from": mail.from, "subject": mail.subject,
                        "content": mail.content.chars().take(2000).collect::<String>(),
                        "createdAt": mail.create_at, "expiresAt": mail.expire_at, "senderId":mail.from, "collectionId":mail.collection_id,
                        "received": mail.receive_at != -1, "expired": mail.expired(now), "claim": claim,
                        "items": mail.items.iter().take(20).map(|item| json!({
                            "id": item.id, "count": item.count, "kind": item.ty, "expiresAt":item.expires_at,
                        })).collect::<Vec<_>>(),
                    }))
                })
                .collect::<Result<_, MailError>>()?;
        Ok(json!({"total":total,"offset":offset,"limit":MAIL_PAGE,"entries":entries}))
    }

    fn revoke_operator_mail(&mut self, uid: &str, id: i64, request_id: &str) -> MailResult {
        let mut list = self.mail_row(uid).map_err(storage)?.unwrap_or_default();
        let index = self.operator_mail_target(uid, &list, id)?;
        list.remove(index);
        self.mail_save_delivery(uid, &list, None, None)
            .map_err(storage)?;
        tracing::info!(uid, mail_id = id, request_id, "operator mail revoked");
        Ok(json!({"id":id}))
    }

    fn operator_mail_owned(&self, uid: &str, id: i64) -> Result<bool, MailError> {
        Ok(self
            .store
            .as_ref()
            .ok_or(MailError::Unavailable)?
            .aux_get(&owner_key(uid, id))
            .map_err(storage)?
            .is_some())
    }

    fn operator_mail_target(
        &self,
        uid: &str,
        list: &[MailItem],
        id: i64,
    ) -> Result<usize, MailError> {
        if id <= 0 {
            return Err(MailError::Invalid("邮件编号无效"));
        }
        let index = list
            .iter()
            .position(|mail| mail.mail_id == id)
            .ok_or(MailError::Conflict("邮件已更新或删除，请刷新后重试"))?;
        if list[index].receive_at != -1 || !self.operator_mail_owned(uid, id)? {
            return Err(MailError::Conflict("仅可操作尚未领取的运营邮件"));
        }
        Ok(index)
    }
}
