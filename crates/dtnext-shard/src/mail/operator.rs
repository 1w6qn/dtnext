use super::next_mail_id;
use crate::ShardWorker;
use dtnext_ops::mail::{MailError, MailOperation};
use dtnext_rules::mail::{MailItem, MailReward, MailTemplate, TYPE_FROM_SYSTEM};
use serde_json::{Value, json};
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
        if matches!(op, MailOperation::Templates) {
            let package = self
                .resources
                .package
                .as_deref()
                .ok_or(MailError::Unavailable)?;
            let rows = dtnext_rules::mail::manual_templates(package).map_err(storage)?;
            return Ok(
                json!({"archiveOpensAt":dtnext_rules::mail::archive_catalog(package).map_err(storage)?.opens_at,"entries":rows}),
            );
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
                        "createdAt": mail.create_at, "expiresAt": mail.expire_at, "senderId":mail.from, "collectionId":mail.collection_id,
                        "received": mail.receive_at != -1, "expired": mail.expired(now),
                        "items": mail.items.iter().take(20).map(|item| json!({
                            "id": item.id, "count": item.count, "kind": item.ty, "expiresAt":item.expires_at,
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
            self.mail_save_delivery(uid, &list, None, None)
                .map_err(storage)?;
            tracing::info!(uid, mail_id = id, request_id, "operator mail revoked");
            return Ok(json!({"id":id}));
        }
        let (draft, confirmation, replace_id) = match op {
            MailOperation::Preview(draft) => (draft, None, None),
            MailOperation::Send { draft, key, digest } => (draft, Some((key, digest)), None),
            MailOperation::Update {
                id,
                draft,
                key,
                digest,
            } => (draft, Some((key, digest)), Some(id)),
            MailOperation::List { .. }
            | MailOperation::Revoke { .. }
            | MailOperation::Templates => unreachable!(),
        };
        let subject = draft.subject.trim();
        let content = draft.content.as_str();
        if subject.is_empty()
            || subject.chars().count() > 80
            || subject.chars().any(char::is_control)
            || content.chars().count() > 2000
            || content
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
            || !(1..=90).contains(&draft.expire_days)
            || draft.items.len() > 10
            || (content.trim().is_empty() && draft.items.is_empty())
        {
            return Err(MailError::Invalid(
                "请填写有效标题、正文或附件；有效期为 1 至 90 天，附件最多 10 项",
            ));
        }
        let package = self
            .resources
            .package
            .clone()
            .ok_or(MailError::Unavailable)?;
        let sender_id = if draft.sender_id.is_empty() {
            dtnext_rules::mail::RHODES_ISLAND_SENDER_ID
        } else {
            draft.sender_id.trim()
        };
        if super::system_sender(Some(&package), sender_id) != sender_id {
            return Err(MailError::Invalid("发件人不是当前内容包的原生 ID"));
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
            let kind = dtnext_rules::mail::reward_kind(&package, &item.id)
                .filter(|kind| {
                    matches!(
                        kind.as_str(),
                        "MATERIAL"
                            | "CARD_EXP"
                            | "GOLD"
                            | "DIAMOND"
                            | "DIAMOND_SHD"
                            | "TKT_RECRUIT"
                            | "TKT_INST_FIN"
                            | "TKT_GACHA"
                            | "TKT_GACHA_10"
                            | "AP_ITEM"
                            | "AP_SUPPLY"
                            | "CHAR"
                            | "CHAR_SKIN"
                            | "FURN"
                            | "HOME_BACKGROUND"
                            | "NAME_CARD_SKIN"
                            | "PLAYER_AVATAR"
                            | "VOUCHER_PICK"
                            | "VOUCHER_MGACHA"
                            | "VOUCHER_CGACHA"
                            | "LINKAGE_TKT_GACHA"
                            | "LINKAGE_TKT_GACHA_10"
                            | "LIMITED_TKT_GACHA_10"
                            | "EXCLUSIVE_TKT_GACHA"
                            | "EXCLUSIVE_TKT_GACHA_10"
                            | "ITEM_PACK"
                            | "MATERIAL_ISSUE_VOUCHER"
                    )
                })
                .ok_or(MailError::Invalid("当前内容包没有可发放的该附件"))?;
            if (kind == "CHAR" && item.count > 8)
                || (matches!(
                    kind.as_str(),
                    "CHAR_SKIN" | "HOME_BACKGROUND" | "NAME_CARD_SKIN" | "PLAYER_AVATAR"
                ) && item.count != 1)
            {
                return Err(MailError::Invalid("干员及所有权附件数量无效"));
            }
            let mut reward = MailReward::new(&item.id, item.count, &kind);
            reward.expires_at = item.expires_at;
            let expiry =
                dtnext_rules::mail::attachment_expiry(&package, &reward).map_err(|_| {
                    MailError::Invalid("该附件缺少原生发放规则或独立有效期，请核对物品与时间")
                })?;
            if expiry.is_some_and(|end| end > 0 && end <= now) {
                return Err(MailError::Invalid(
                    "附件原生或指定期限已过，不能补发失效物品",
                ));
            }
            let name = package
                .record("item_table", "Items", &item.id)
                .and_then(|row| row.str("Name"))
                .unwrap_or(&item.id);
            entries.push(json!({"id":item.id,"name":name,"kind":kind,"count":item.count,"expiresAt":expiry.filter(|end|*end>0)}));
            rewards.push(reward);
        }
        let mut template = MailTemplate {
            mail_type: TYPE_FROM_SYSTEM.to_owned(),
            from: sender_id.to_owned(),
            subject: subject.to_owned(),
            content: content.to_owned(),
            expire_days: draft.expire_days,
            items: rewards,
            collection_id: draft.collection_id.clone(),
            ..Default::default()
        };
        if !draft.collection_id.is_empty() {
            let entry = dtnext_rules::mail::archive_entry(&package, &draft.collection_id)
                .ok_or(MailError::Invalid("所选盖戳不在当前原生邮件夹目录"))?;
            let delivery = MailItem::from_template(uid, 0, &template, now);
            if !entry.matches_delivery(&delivery) {
                return Err(MailError::Invalid(
                    "盖戳内容须与原包完全一致；修改正文、发件人或附件时请移除盖戳",
                ));
            }
            if entry.kind != 0 {
                let player = &mut self.player_mut(uid).map_err(storage)?.player;
                let birthday = player
                    .get_i64(&["status", "birthday", "month"])
                    .zip(player.get_i64(&["status", "birthday", "day"]));
                let registered_at = player.get_i64_or_zero(&["status", "registerTs"]);
                let actual = dtnext_rules::mail::archive_for_delivery(
                    &package,
                    birthday,
                    registered_at,
                    &delivery,
                )
                .ok_or(MailError::Invalid(
                    "当前玩家的生日或入职日期不符合这封盖戳的原生条件；可移除盖戳再手动补发",
                ))?;
                if actual.id != entry.id {
                    return Err(MailError::Invalid("动态盖戳与当前玩家条件不一致"));
                }
                if actual.kind == 1 {
                    template.archive_extra = Some(actual);
                }
            }
        }
        let draft_json = json!({"uid":uid,"subject":subject,"content":content,"expireDays":draft.expire_days,
            "senderId":sender_id,"collectionId":draft.collection_id,"items":entries});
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
            // 旧客户端可能保有旧附件信息；换 ID 令旧领取请求失败，而非发放另一组附件。
            list.remove(index);
        } else if list.len() >= MAX_INBOX {
            return Err(MailError::Conflict("邮箱达到运营写入上限"));
        }
        let id = next_mail_id(&mut next).map_err(storage)?;
        list.push(MailItem::from_template(uid, id, &template, now));
        // 行、序号和发件回执同时落盘；发信不改玩家资产，领取继续走原事务。
        let receipt = json!({"id":id, "digest":digest, "createdAt":now, "requestId":request_id, "replacesId":replace_id});
        let receipt = (receipt_key, serde_json::to_vec(&receipt).map_err(storage)?);
        let owner = (owner_key(uid, id), b"1".to_vec());
        self.mail_save_delivery(uid, &list, Some(id), [receipt, owner])
            .map_err(storage)?;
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
