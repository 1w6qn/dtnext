use super::{MAIL_ROW_PREFIX, MAIL_SEQ_KEY};
use crate::ShardWorker;
use dtnext_core::ops_mail::{MailError, MailOperation};
use dtnext_rules::mail::{MailItem, MailReward, MailTemplate, TYPE_FROM_SYSTEM};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const MAIL_PAGE: usize = 20;
const MAX_INBOX: usize = 1000;

fn storage(error: impl std::fmt::Debug) -> MailError {
    tracing::warn!(?error, "operator mailbox storage failed");
    MailError::Unavailable
}

fn next_id(next: &mut i64) -> Result<i64, MailError> {
    *next = next.checked_add(1).ok_or(MailError::Unavailable)?;
    Ok(*next)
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
                    json!({
                        "id": mail.mail_id, "from": mail.from, "subject": mail.subject,
                        "content": mail.content.chars().take(2000).collect::<String>(),
                        "createdAt": mail.create_at, "expiresAt": mail.expire_at,
                        "received": mail.receive_at > 0, "expired": mail.expired(now),
                        "items": mail.items.iter().take(20).map(|item| json!({
                            "id": item.id, "count": item.count, "kind": item.ty,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            return Ok(
                json!({"total": total, "offset": offset, "limit": MAIL_PAGE, "entries": entries}),
            );
        }
        let (draft, confirmation) = match op {
            MailOperation::Preview(draft) => (draft, None),
            MailOperation::Send { draft, key, digest } => (draft, Some((key, digest))),
            MailOperation::List { .. } => unreachable!(),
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
            let receipt: Value = serde_json::from_slice(&bytes).map_err(storage)?;
            if receipt["digest"].as_str() != Some(confirmed.as_str()) || confirmed != digest {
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
            None => {
                let mut initial = Vec::new();
                for template in &self.resources.mail_seed {
                    initial.push(MailItem::from_template(
                        uid,
                        next_id(&mut next)?,
                        template,
                        now,
                    ));
                }
                initial
            }
        };
        if list.len() >= MAX_INBOX {
            return Err(MailError::Conflict("邮箱达到运营写入上限"));
        }
        next = next.max(list.iter().map(|mail| mail.mail_id).max().unwrap_or(0));
        let id = next_id(&mut next)?;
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
        let receipt = json!({"id":id, "digest":digest, "createdAt":now, "requestId":request_id});
        self.store
            .as_ref()
            .ok_or(MailError::Unavailable)?
            .aux_apply_durable(&[
                (
                    format!("{MAIL_ROW_PREFIX}{uid}"),
                    serde_json::to_vec(&list).map_err(storage)?,
                ),
                (
                    MAIL_SEQ_KEY.to_owned(),
                    serde_json::to_vec(&id).map_err(storage)?,
                ),
                (receipt_key, serde_json::to_vec(&receipt).map_err(storage)?),
            ])
            .map_err(storage)?;
        tracing::info!(
            uid,
            mail_id = id,
            attachments = draft.items.len(),
            request_id,
            "operator mail sent"
        );
        Ok(json!({"id":id,"alreadySent":false}))
    }
}
