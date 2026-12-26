use super::*;
use dtnext_data::Package;
use dtnext_ops::mail::MailAttachment;
use dtnext_rules::mail::{MailReward, TYPE_FROM_SYSTEM};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

impl ShardWorker {
    pub(super) fn prepare_operator_mail(
        &mut self,
        uid: &str,
        now: i64,
        draft: &MailDraft,
    ) -> Result<PreparedMail, MailError> {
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
        if system_sender(Some(&package), sender_id) != sender_id {
            return Err(MailError::Invalid("发件人不是当前内容包的原生 ID"));
        }
        let (rewards, entries) = attachments(&package, now, &draft.items)?;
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
        if !template.collection_id.is_empty() {
            self.attach_mail_archive(uid, now, &package, &mut template)?;
        }
        let preview = json!({
            "uid":uid, "subject":subject, "content":content, "expireDays":draft.expire_days,
            "senderId":sender_id, "collectionId":draft.collection_id, "items":entries,
        });
        let digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&preview).map_err(storage)?)
        );
        Ok(PreparedMail {
            template,
            preview,
            digest,
        })
    }

    fn attach_mail_archive(
        &mut self,
        uid: &str,
        now: i64,
        package: &Package,
        template: &mut MailTemplate,
    ) -> Result<(), MailError> {
        let entry = dtnext_rules::mail::archive_entry(package, &template.collection_id)
            .ok_or(MailError::Invalid("所选盖戳不在当前原生邮件夹目录"))?;
        let delivery = MailItem::from_template(uid, 0, template, now);
        if !entry.matches_delivery(&delivery) {
            return Err(MailError::Invalid(
                "盖戳内容须与原包完全一致；修改正文、发件人或附件时请移除盖戳",
            ));
        }
        if entry.kind == 0 {
            return Ok(());
        }
        let player = &mut self.player_mut(uid).map_err(storage)?.player;
        let birthday = player
            .get_i64(&["status", "birthday", "month"])
            .zip(player.get_i64(&["status", "birthday", "day"]));
        let registered_at = player.get_i64_or_zero(&["status", "registerTs"]);
        let actual =
            dtnext_rules::mail::archive_for_delivery(package, birthday, registered_at, &delivery)
                .ok_or(MailError::Invalid(
                "当前玩家的生日或入职日期不符合这封盖戳的原生条件；可移除盖戳再手动补发",
            ))?;
        if actual.id != entry.id {
            return Err(MailError::Invalid("动态盖戳与当前玩家条件不一致"));
        }
        if actual.kind == 1 {
            template.archive_extra = Some(actual);
        }
        Ok(())
    }
}

fn attachments(
    package: &Package,
    now: i64,
    items: &[MailAttachment],
) -> Result<(Vec<MailReward>, Vec<Value>), MailError> {
    let mut rewards = Vec::with_capacity(items.len());
    let mut entries = Vec::with_capacity(items.len());
    let mut ids = HashSet::new();
    for item in items {
        if item.id.is_empty()
            || item.id.len() > 100
            || !(1..=1_000_000).contains(&item.count)
            || !ids.insert(item.id.as_str())
        {
            return Err(MailError::Invalid(
                "附件 ID 不得重复，数量须为 1 至 1000000",
            ));
        }
        let kind = dtnext_rules::mail::reward_kind(package, &item.id)
            .filter(|kind| allowed_attachment(kind))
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
        let expiry = dtnext_rules::mail::attachment_expiry(package, &reward).map_err(|_| {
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
    Ok((rewards, entries))
}

fn allowed_attachment(kind: &str) -> bool {
    matches!(
        kind,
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
}
