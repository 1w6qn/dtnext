//! 邮箱 aux 存储、领取事务与收集记录。

mod operator;

use crate::player_ops::mail::MailGrantItem;
use super::*;
use std::collections::{BTreeMap, HashSet};
use dtnext_rules::mail::{MailItem, MailState};

/// 状态库 aux 里邮箱行的 key 前缀（"mail:<uid>"）。
const MAIL_ROW_PREFIX: &str = "mail:";
const MAIL_RECEIPTS_PREFIX: &str = "mail-claims:";

#[derive(serde::Serialize, serde::Deserialize)]
struct ReceiptInbox<T> {
    version: u8,
    inbox: T,
}
/// 邮件 id 计数器（跨账号单调，起始 1000000）。
const MAIL_SEQ_KEY: &str = "mail:seq";
/// 旧邮件库导入标记（每个分片库一次）。
const MAIL_IMPORTED_KEY: &str = "mail:imported";

pub(super) struct CachedMailMeta {
    from: i64,
    until: Option<i64>,
    bytes: Bytes,
}

#[derive(Clone, Copy)]
enum MailReplyKind {
    Single,
    Batch,
    Remove,
}

fn decode_mail<T: serde::de::DeserializeOwned + 'static>(bytes: &[u8]) -> Result<T, ShardError> {
    dtnext_json::from_slice(bytes).map_err(|err| ShardError::internal(format!("decode mail state: {err}")))
}

fn encode_mail<T: serde::Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(|err| ShardError::internal(format!("encode mail state: {err}")))
}

fn legacy_inbox_rows(uid: &str, body: Vec<u8>) -> Vec<(String, Vec<u8>)> {
    vec![
        (format!("{MAIL_ROW_PREFIX}{uid}"), body),
        (format!("{MAIL_RECEIPTS_PREFIX}{uid}"), b"null".to_vec()),
    ]
}

/// System senders are resource IDs in the native client, not display text.
/// Legacy/template mail can contain labels; normalize only the outgoing view.
fn system_sender<'a>(package: Option<&'a dtnext_data::Package>, sender: &'a str) -> &'a str {
    use dtnext_rules::mail::RHODES_ISLAND_SENDER_ID;
    if sender == "罗德岛" {
        return RHODES_ISLAND_SENDER_ID;
    }
    let Some(package) = package else { return sender };
    let Some(senders) = package.root_record("display_meta_table", "clz_Torappu_DisplayMetaData")
        .and_then(|root| root.table("MailSenderData"))
        .and_then(|data| data.list("SenderDict"))
    else {
        return sender;
    };
    let mut exact = false;
    let mut fallback_known = false;
    let mut labels = Vec::new();
    for row in (0..senders.len()).filter_map(|index| senders.table(index)) {
        let Some(key) = row.str("Key") else { continue };
        exact |= key == sender;
        fallback_known |= key == RHODES_ISLAND_SENDER_ID;
        if !sender.is_empty() && row.table("Value").and_then(|value| value.str("SenderName")) == Some(sender) {
            labels.push(key);
        }
    }
    if exact {
        return sender;
    }
    if let [id] = labels.as_slice() {
        return id;
    }
    // Native avatar lookup also handles character IDs independently of SenderDict.
    if dtnext_rules::home::char_known(package, sender) {
        return sender;
    }
    if fallback_known { RHODES_ISLAND_SENDER_ID } else { sender }
}
fn next_mail_id(sequence: &mut i64) -> Result<i64, ShardError> {
    *sequence = sequence
        .checked_add(1)
        .ok_or_else(|| ShardError::internal("邮件编号已用尽"))?;
    Ok(*sequence)
}

impl ShardWorker {
    /// 读邮箱行；缺行返回 None（= 该账号尚未初始化）。
    fn mail_row(&self, uid: &str) -> Result<Option<Vec<MailItem>>, ShardError> {
        let Some(store) = self.store.as_ref() else {
            return Err(ShardError::unavailable("邮件存储需要分片持久化"));
        };
        let bytes = store
            .aux_get(&format!("{MAIL_ROW_PREFIX}{uid}"))
            .map_err(anyhow_to_shard)?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        if bytes.first() == Some(&b'{') {
            let row: ReceiptInbox<Vec<MailItem>> = decode_mail(&bytes)?;
            if row.version != 1 {
                return Err(ShardError::internal("unsupported mail inbox version".to_owned()));
            }
            let receipts = self.mail_claim_receipts(uid)?
                .ok_or_else(|| ShardError::internal("missing mail claim receipts".to_owned()))?;
            let mut inbox = row.inbox;
            let mut matched = 0;
            for mail in &mut inbox {
                if let Some(&received) = receipts.get(&mail.mail_id) {
                    if mail.receive_at != -1 || mail.is_survey() {
                        return Err(ShardError::internal("inconsistent mail claim receipt".to_owned()));
                    }
                    mail.receive_at = received;
                    mail.state = 1;
                    matched += 1;
                }
            }
            if matched != receipts.len() {
                return Err(ShardError::internal("orphaned mail claim receipt".to_owned()));
            }
            return Ok(Some(inbox));
        }
        match dtnext_json::from_slice::<Vec<MailItem>>(&bytes) {
            Ok(list) => Ok(Some(list)),
            Err(err) => Err(ShardError::internal(format!("邮件存储损坏：{err}"))),
        }
    }

    /// 取邮箱行；首次访问按种子模板生成（跨账号单调 mailId，最小 1000000）。
    fn mail_ensure_row(&mut self, uid: &str, now: i64) -> Result<Vec<MailItem>, ShardError> {
        let list = match self.mail_row(uid)? {
            Some(list) => list,
            None => self.mail_seed_row(uid, now)?,
        };
        self.refresh_collection(uid, now)?;
        self.mail_deliver_collection_refunds(uid, list)
    }

    fn mail_claim_receipts(&self, uid: &str) -> Result<Option<BTreeMap<i64, i64>>, ShardError> {
        let store = self.store.as_ref().ok_or_else(|| ShardError::internal("mail store not available".to_owned()))?;
        let bytes = store.aux_get(&format!("{MAIL_RECEIPTS_PREFIX}{uid}")).map_err(anyhow_to_shard)?;
        match bytes {
            Some(bytes) => decode_mail(&bytes),
            None => Ok(None),
        }
    }

    fn mail_sequence(&self) -> Result<i64, ShardError> {
        let store = self.store.as_ref()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        let sequence = store.aux_get(MAIL_SEQ_KEY).map_err(anyhow_to_shard)?
            .map(|bytes| dtnext_json::from_slice::<i64>(&bytes))
            .transpose().map_err(|err| ShardError::internal(format!("decode mail sequence: {err}")))?;
        Ok(sequence.unwrap_or(999_999).max(999_999))
    }

    fn mail_prepare_seed(
        &self,
        uid: &str,
        now: i64,
        next: &mut i64,
    ) -> Result<Vec<MailItem>, ShardError> {
        let mut list = Vec::with_capacity(self.resources.mail_seed.len());
        for template in &self.resources.mail_seed {
            list.push(MailItem::from_template(uid, next_mail_id(next)?, template, now));
        }
        Ok(list)
    }

    fn mail_seed_row(&mut self, uid: &str, now: i64) -> Result<Vec<MailItem>, ShardError> {
        let mut next = self.mail_sequence()?;
        let list = self.mail_prepare_seed(uid, now, &mut next)?;
        self.mail_save_delivery(uid, &list, (!list.is_empty()).then_some(next), None)?;
        Ok(list)
    }

    fn mail_save_delivery(
        &mut self,
        uid: &str,
        list: &[MailItem],
        sequence: Option<i64>,
        extra_rows: impl IntoIterator<Item = (String, Vec<u8>)>,
    ) -> Result<(), ShardError> {
        let row = serde_json::to_vec(list)
            .map_err(|err| ShardError::internal(format!("encode mail row: {err}")))?;
        let mut rows = legacy_inbox_rows(uid, row);
        if let Some(sequence) = sequence {
            let counter = serde_json::to_vec(&sequence)
                .map_err(|err| ShardError::internal(format!("encode mail sequence: {err}")))?;
            rows.push((MAIL_SEQ_KEY.to_owned(), counter));
        }
        rows.extend(extra_rows);
        self.store.as_ref()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?
            .aux_apply_durable(&rows)
            .map_err(anyhow_to_shard)?;
        self.invalidate_mail_meta(uid);
        Ok(())
    }

    fn invalidate_mail_meta(&mut self, uid: &str) {
        if let Some(player) = self.players.get_mut(uid) {
            player.mail_meta_cache = None;
        }
    }

    fn mail_deliver_collection_refunds(
        &mut self,
        uid: &str,
        mut list: Vec<MailItem>,
    ) -> Result<Vec<MailItem>, ShardError> {
        use dtnext_rules::mission::collection;

        let live = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if !collection::has_pending_refunds(live) {
            return Ok(list);
        }
        let mut prepared = live.fork();
        let refunds = collection::take_refunds(&mut prepared)?;
        let mut next = self.mail_sequence()?.max(list.iter().map(|mail| mail.mail_id).max().unwrap_or(0));
        for refund in refunds {
            let id = next_mail_id(&mut next)?;
            let template = dtnext_rules::mail::MailTemplate {
                mail_type: dtnext_rules::mail::TYPE_FROM_SYSTEM.to_owned(),
                from: dtnext_rules::mail::RHODES_ISLAND_SENDER_ID.to_owned(),
                subject: format!("{}积分折返", refund.name),
                content: "活动超出上限的积分已按 1:20 兑换为龙门币。".to_owned(),
                items: vec![dtnext_rules::mail::MailReward::new("4001", refund.count, "GOLD")],
                ..Default::default()
            };
            list.push(MailItem::from_template(uid, id, &template, refund.created_at));
        }

        let row = serde_json::to_vec(&list).map_err(|err| ShardError::internal(err.to_string()))?;
        let sequence = serde_json::to_vec(&next).map_err(|err| ShardError::internal(err.to_string()))?;
        let store = self.store.as_mut()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        // 先保留邮件编号。需要重试时可以跳号，待发记录和邮箱仍在同一事务结清。
        store.aux_set(MAIL_SEQ_KEY, &sequence).map_err(anyhow_to_shard)?;
        store.save_player_and_aux_rows(uid, &mut prepared, &legacy_inbox_rows(uid, row))
            .map_err(anyhow_to_shard)?;
        self.invalidate_mail_meta(uid);
        self.players.get_mut(uid).expect("player was prepared").publish_state(prepared);
        Ok(list)
    }

    /// 把旧邮件库（data/mails.json）一次性导入状态库；置导入标记后不再尝试。
    pub(super) fn import_legacy_mail(&mut self, path: Option<&std::path::Path>) {
        let Some(path) = path else {
            return;
        };
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.aux_get(MAIL_IMPORTED_KEY) {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "read mail import marker failed; skipping import");
                return;
            }
        }
        if !path.exists() {
            if let Err(err) = store.aux_set(MAIL_IMPORTED_KEY, b"1") {
                tracing::warn!(error = %err, "write mail import marker failed");
            }
            return;
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "read legacy mail store failed");
                return;
            }
        };
        let state: MailState = match dtnext_json::from_slice(&bytes) {
            Ok(state) => state,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "parse legacy mail store failed; leaving file");
                return;
            }
        };
        let mut imported = 0usize;
        let mut max_id = 0i64;
        for (uid, list) in &state.user {
            let row = match serde_json::to_vec(list) {
                Ok(row) => row,
                Err(err) => {
                    tracing::warn!(uid = %uid, error = %err, "encode legacy mail row failed");
                    continue;
                }
            };
            match store.aux_apply_durable(&legacy_inbox_rows(uid, row)) {
                Ok(()) => imported += 1,
                Err(err) => {
                    tracing::warn!(uid = %uid, error = %err, "import legacy mail row failed");
                    continue;
                }
            }
            if let Some(id) = list.iter().map(|mail| mail.mail_id).max() {
                max_id = max_id.max(id);
            }
        }
        if max_id > 0 {
            if let Ok(bytes) = serde_json::to_vec(&max_id) {
                if let Err(err) = store.aux_set(MAIL_SEQ_KEY, &bytes) {
                    tracing::warn!(error = %err, "import mail id counter failed");
                }
            }
        }
        if let Err(err) = store.aux_set(MAIL_IMPORTED_KEY, b"1") {
            tracing::warn!(error = %err, "write mail import marker failed");
        }
        tracing::info!(
            path = %path.display(),
            users = imported,
            "imported legacy mail store into state database"
        );
    }

    /// /mail/getMetaInfoList：元信息（响应只有 result，没有 delta）。
    pub(super) fn mail_meta(&mut self, uid: &str, now: i64) -> ShardResult {
        let cached = self.players.get(uid).and_then(|player| player.mail_meta_cache.as_ref())
            .filter(|cache| cache.from <= now && cache.until.is_none_or(|until| now < until))
            .map(|cache| cache.bytes.clone());
        let list = if let Some(bytes) = cached {
            self.refresh_collection(uid, now)?;
            let live = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
            if !dtnext_rules::mission::collection::has_pending_refunds(live) {
                return Ok(ShardReply { bytes, gzip: false });
            }
            let list = self.mail_row(uid)?.unwrap_or_default();
            self.mail_deliver_collection_refunds(uid, list)?
        } else {
            self.mail_ensure_row(uid, now)?
        };
        let payload = serde_json::json!({ "result": MailState::meta_for(&list, now) });
        let bytes = serde_json::to_vec(&payload)
            .map_err(|err| ShardError::internal(format!("encode mail meta: {err}")))?;
        let bytes = Bytes::from(bytes);
        if bytes.len() <= 16 * 1024 {
            let mut from = i64::MIN;
            let mut until: Option<i64> = None;
            for mail in &list {
                if !mail.has_attachment() || mail.expire_at <= 0 { continue; }
                if mail.expire_at <= now {
                    from = from.max(mail.expire_at);
                } else {
                    until = Some(until.map_or(mail.expire_at, |next| next.min(mail.expire_at)));
                }
            }
            if let Some(player) = self.players.get_mut(uid) {
                player.mail_meta_cache = Some(CachedMailMeta { from, until, bytes: bytes.clone() });
            }
        }
        Ok(ShardReply { bytes, gzip: false })
    }

    /// /mail/listMailBox：请求三列表任一命中即返回整封邮件。
    pub(super) fn mail_list(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let out = state.mailbox(uid, mail_ids, sys_mail_ids, survey_mail_ids);
        let surveys: Vec<_> = out.iter().filter_map(MailItem::as_survey_item).collect();
        let package = self.resources.package.as_deref();
        let normal: Vec<_> = out.into_iter().filter(|mail| !mail.is_survey()).map(|mut mail| {
            if mail.ty == dtnext_rules::mail::TYPE_FROM_SYSTEM {
                let sender = system_sender(package, &mail.from);
                if sender != mail.from {
                    mail.from = sender.to_owned();
                }
            }
            mail.archive_extra = None;
            mail
        }).collect();
        let normal = serde_json::to_vec(&normal)
            .map_err(|err| ShardError::internal(format!("encode mail box: {err}")))?;
        let surveys = serde_json::to_vec(&surveys)
            .map_err(|err| ShardError::internal(format!("encode survey mail box: {err}")))?;
        Ok(ShardReply {
            bytes: Bytes::from(response::list_mail_box_body(&normal, &surveys, EMPTY_DELTA)),
            gzip: false,
        })
    }

    /// /mail/receiveMail：先在独立状态准备，再原子提交邮箱、奖励和收藏历史。
    pub(super) fn mail_receive(
        &mut self,
        uid: &str,
        now: i64,
        mail_id: i64,
        request_type: Option<&str>,
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let claim = state.receive(uid, mail_id, request_type, now);
        if claim.claims.is_empty() {
            return Ok(ShardReply {
                bytes: Bytes::from(response::receive_mail_body(0, b"[]", EMPTY_DELTA)),
                gzip: false,
            });
        }
        let list = state.user.remove(uid).unwrap_or_default();
        self.mail_commit(uid, now, &list, &list, &claim, MailReplyKind::Single)
    }

    /// /mail/receiveAllMail：所有邮件和奖励作为同一事务提交。
    pub(super) fn mail_receive_all(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let claim = state.receive_all(uid, mail_ids, sys_mail_ids, survey_mail_ids, now);
        if claim.claims.is_empty() {
            return Ok(ShardReply {
                bytes: Bytes::from(response::receive_all_mail_body(b"[]", EMPTY_DELTA)),
                gzip: false,
            });
        }
        let list = state.user.remove(uid).unwrap_or_default();
        self.mail_commit(uid, now, &list, &list, &claim, MailReplyKind::Batch)
    }

    /// /mail/removeAllReceivedMail：只删命中范围的已读邮件，保留独立收藏历史。
    pub(super) fn mail_remove_all(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list.clone());
        let removed = state.remove_all_received(uid, mail_ids, sys_mail_ids, survey_mail_ids);
        if removed > 0 {
            let remaining = state.user.remove(uid).unwrap_or_default();
            return self.mail_commit(
                uid,
                now,
                &remaining,
                &list,
                &dtnext_rules::mail::MailClaim::default(),
                MailReplyKind::Remove,
            );
        }
        tracing::info!(removed, "removeAllReceivedMail");
        Ok(ShardReply {
            bytes: Bytes::from(response::remove_all_received_mail_body(EMPTY_DELTA)),
            gzip: false,
        })
    }

    /// 保守兼容旧邮箱：仅成功读过/领过的普通邮件可回填，绝不从展示目录造历史。
    fn mail_collection_history(player: &mut PlayerState, list: &[MailItem]) -> BTreeSet<String> {
        let mut ids: BTreeSet<String> = player
            .get(&["dnExt", "mailCollection", "collections"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|value| value.as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        ids.extend(
            list.iter()
                .filter(|mail| !mail.is_survey() && (mail.receive_at != -1 || mail.state == 1))
                .map(|mail| mail.collection_id.as_str())
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
        );
        ids
    }

    fn mail_collection_extra(
        player: &mut PlayerState,
        list: &[MailItem],
        owned: &BTreeSet<String>,
    ) -> BTreeMap<String, dtnext_rules::mail::MailArchiveItem> {
        let previous = player.get(&["dnExt", "mailCollection", "extra"]);
        let mut entries = BTreeMap::new();
        if let Some(rows) = previous.as_ref().and_then(serde_json::Value::as_object) {
            for (id, row) in rows {
                if let Ok(entry) = serde_json::from_value::<dtnext_rules::mail::MailArchiveItem>(row.clone()) {
                    if owned.contains(id) && entry.matches(id) {
                        entries.insert(id.clone(), entry);
                    }
                }
            }
        }
        for mail in list {
            if mail.is_survey() || (mail.receive_at == -1 && mail.state != 1) {
                continue;
            }
            if let Some(entry) = mail.archive_extra.as_ref().filter(|entry| {
                owned.contains(&mail.collection_id) && entry.matches(&mail.collection_id)
            }) {
                entries.entry(entry.id.clone()).or_insert_with(|| entry.clone());
            }
        }
        entries
    }

    /// 邮件与玩家奖励必须落在一个 redb Immediate 事务里，不能靠“标记后回滚”补偿。
    fn mail_commit(
        &mut self,
        uid: &str,
        now: i64,
        inbox: &[MailItem],
        archive_source: &[MailItem],
        claim: &dtnext_rules::mail::MailClaim,
        kind: MailReplyKind,
    ) -> ShardResult {
        let package = self.resources.package.clone();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let claimed: HashSet<i64> = claim.claims.iter().map(|(id, _)| *id).collect();
        let previously_read: Vec<_> = archive_source
            .iter()
            .filter(|mail| !claimed.contains(&mail.mail_id))
            .cloned()
            .collect();
        let previous = Self::mail_collection_history(&mut prepared, &previously_read);
        let history = Self::mail_collection_history(&mut prepared, archive_source);
        let newly_unlocked: Vec<_> = history.difference(&previous).cloned().collect();
        let rewards: Vec<_> = Self::mail_grant_items_from_rewards(&claim.items)
            .into_iter()
            .map(|item| dtnext_rules::RewardBundle::new(item.id, item.count, item.item_type))
            .collect();
        let outcome = dtnext_rules::grant::grant_rewards_with_chars(
            &mut prepared,
            package
                .as_deref()
                .ok_or_else(|| ShardError::unavailable("内容包未加载，无法领取附件"))?,
            now,
            &rewards,
        )
        .map_err(ShardError::from)?;
        if !history.is_empty() {
            prepared
                .set_value(
                    &["dnExt", "mailCollection", "collections"],
                    serde_json::json!(history),
                )
                .map_err(anyhow_to_shard)?;
        }
        let extra = Self::mail_collection_extra(&mut prepared, archive_source, &history);
        if !extra.is_empty() {
            prepared
                .set_value(&["dnExt", "mailCollection", "extra"], serde_json::json!(extra))
                .map_err(anyhow_to_shard)?;
        }
        // 普通附件仍按 type+id 聚合；干员保留逐次 charGet，不能把获取明细合并掉。
        let mut reward_items: Vec<serde_json::Value> = Vec::new();
        for item in &outcome.reward_items {
            if item.get("charGet").is_some_and(serde_json::Value::is_null) {
                if let Some(existing) = reward_items.iter_mut().find(|existing| {
                    existing.get("type") == item.get("type")
                        && existing.get("id") == item.get("id")
                        && existing
                            .get("charGet")
                            .is_some_and(serde_json::Value::is_null)
                }) {
                    existing["count"] = serde_json::json!(existing["count"]
                        .as_i64()
                        .unwrap_or(0)
                        .saturating_add(item["count"].as_i64().unwrap_or(0)));
                    continue;
                }
            }
            reward_items.push(item.clone());
        }
        let items = serde_json::to_vec(&reward_items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let mut staged = PlayerWorker::new(prepared, package);
        let part = staged.take_delta_part();
        let encoded = match kind {
            MailReplyKind::Single => response::receive_mail_body(0, &items, part.as_bytes()),
            MailReplyKind::Batch => response::receive_all_mail_body(&items, part.as_bytes()),
            MailReplyKind::Remove => response::remove_all_received_mail_body(part.as_bytes()),
        };
        let bytes = if newly_unlocked.is_empty() {
            encoded
        } else {
            let messages = newly_unlocked.iter().map(|id| serde_json::json!({
                "path": "unlockMailCollection", "payload": { "collectionId": id },
            })).collect();
            crate::response_push::attach(&encoded, messages, false)?
        };
        let rows = if matches!(kind, MailReplyKind::Remove) {
            legacy_inbox_rows(uid, encode_mail(inbox)?)
        } else if let Some(mut receipts) = self.mail_claim_receipts(uid)? {
            receipts.extend(claim.claims.iter().copied());
            vec![(format!("{MAIL_RECEIPTS_PREFIX}{uid}"), encode_mail(&receipts)?)]
        } else if inbox.iter().map(|mail| mail.mail_id).collect::<HashSet<_>>().len() == inbox.len() {
            // The object envelope makes old servers reject the migrated inbox
            // rather than read stale attachment flags and grant again.
            vec![
                (format!("{MAIL_ROW_PREFIX}{uid}"), encode_mail(&ReceiptInbox { version: 1, inbox })?),
                (format!("{MAIL_RECEIPTS_PREFIX}{uid}"), b"{}".to_vec()),
            ]
        } else {
            legacy_inbox_rows(uid, encode_mail(inbox)?)
        };
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        // 当前工作区已经包含 seq < next_seq 的所有操作；与邮箱一起提交这个恢复边界。
        store
            .save_player_and_aux_rows(uid, &mut staged.player, &rows)
            .map_err(anyhow_to_shard)?;
        self.invalidate_mail_meta(uid);
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(staged.player);
        tracing::info!(
            uid,
            claims = claim.claims.len(),
            items = outcome.items.len(),
            "mail transaction committed"
        );
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #6：邮件附件发放（先写 WAL，再按条目入账）。
    pub(super) fn mail_grant_items(
        &mut self,
        uid: &str,
        now: i64,
        items: &[MailGrantItem],
        all: bool,
    ) -> ShardResult {
        let rewards: Vec<dtnext_rules::RewardBundle> = items.iter().map(|item| {
            dtnext_rules::RewardBundle::new(item.id.clone(), item.count, item.item_type.clone())
        }).collect();
        self.commit_user_request_checked(uid, now, OP_GRANT_MAIL_ITEMS, |p, _| p.mail_grant_items_response(now, &rewards, all))
    }

    /// 邮件附件（MailReward）→ 分片入账条目（过滤空 id / 非正数量）。
    fn mail_grant_items_from_rewards(items: &[dtnext_rules::mail::MailReward]) -> Vec<MailGrantItem> {
        items
            .iter()
            .filter(|item| item.count > 0 && !item.id.is_empty())
            .map(|item| MailGrantItem {
                id: item.id.clone(),
                count: item.count,
                item_type: item.ty.clone(),
            })
            .collect()
    }
    /// /mailCollection/getList：按玩家的独立历史读取；旧已读邮件仅作保守回填来源。
    pub(super) fn mail_collection_snapshot(&mut self, uid: &str) -> ShardResult {
        let inbox = self.mail_row(uid)?.unwrap_or_default();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let history = Self::mail_collection_history(&mut player.player, &inbox);
        // 客户端可能比服务端内容包新；已拥有的记录不能再被旧展示目录过滤掉。
        let extra = Self::mail_collection_extra(&mut player.player, &inbox, &history);
        let collections: Vec<_> = history.into_iter().collect();
        tracing::info!(count = collections.len(), "getMailCollectionList");
        let body = serde_json::to_vec(&serde_json::json!({
            "collections": collections,
            "extra": extra.into_values().collect::<Vec<_>>(),
        }))
        .map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(body),
            gzip: false,
        })
    }
}

impl PlayerWorker {
    /// 模块 #6：邮件附件发放的规则处理；按 all 拼 receiveMail/receiveAllMail 的完整响应体。
    pub(super) fn mail_grant_items_response(
        &mut self,
        now: i64,
        items: &[dtnext_rules::RewardBundle],
        all: bool,
    ) -> ShardResult {
        let mut prepared = self.player.fork();
        let granted =
            dtnext_rules::grant_rewards(&mut prepared, self.package.as_deref(), now, items)
                .map_err(ShardError::from)?;
        tracing::info!(items = granted.len(), all, "mailGrantItems");
        let items = Self::granted_items_json(&granted)?;
        self.player = prepared;
        let part = self.take_delta_part();
        let bytes = if all {
            response::receive_all_mail_body(&items, part.as_bytes())
        } else {
            response::receive_mail_body(0, &items, part.as_bytes())
        };
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }
}
