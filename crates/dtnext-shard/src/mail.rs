mod operator;

use super::*;
use dtnext_rules::mail::{self, MailItem};
use std::collections::{BTreeMap, HashSet};

const MAIL_RECEIPTS_PREFIX: &str = "mail-claims:";

#[derive(serde::Serialize, serde::Deserialize)]
struct ReceiptInbox<T> {
    version: u8,
    inbox: T,
}

const FIRST_MAIL_ID: i64 = 1_000_000;
const MAIL_SEQ_KEY: &str = "mail:seq";

fn inbox_key(uid: &str) -> String {
    // 保留已有邮箱的键名，避免合法 UID seq 与分片编号计数器共用一行。
    match uid {
        "seq" => "mail-inbox:seq".to_owned(),
        _ => format!("mail:{uid}"),
    }
}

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
    dtnext_json::from_slice(bytes)
        .map_err(|err| ShardError::internal(format!("decode mail state: {err}")))
}

fn encode_mail<T: serde::Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value)
        .map_err(|err| ShardError::internal(format!("encode mail state: {err}")))
}

fn inbox_rows(uid: &str, inbox: &[MailItem]) -> Result<Vec<(String, Vec<u8>)>, ShardError> {
    let mut ids = HashSet::with_capacity(inbox.len());
    if inbox.iter().any(|mail| !ids.insert(mail.mail_id)) {
        return Err(ShardError::internal("duplicate mail id in inbox"));
    }
    Ok(vec![
        (
            inbox_key(uid),
            encode_mail(&ReceiptInbox { version: 1, inbox })?,
        ),
        (format!("{MAIL_RECEIPTS_PREFIX}{uid}"), b"{}".to_vec()),
    ])
}

/// System senders are resource IDs in the native client, not display text.
/// Only normalize template labels in the outgoing view.
pub(super) fn system_sender<'a>(
    package: Option<&'a dtnext_data::Package>,
    sender: &'a str,
) -> &'a str {
    use dtnext_rules::mail::RHODES_ISLAND_SENDER_ID;
    if sender == "罗德岛" {
        return RHODES_ISLAND_SENDER_ID;
    }
    let Some(package) = package else {
        return sender;
    };
    let Some(senders) = package
        .root_record("display_meta_table", "clz_Torappu_DisplayMetaData")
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
        if !sender.is_empty()
            && row.table("Value").and_then(|value| value.str("SenderName")) == Some(sender)
        {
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
    if fallback_known {
        RHODES_ISLAND_SENDER_ID
    } else {
        sender
    }
}
fn next_mail_id(sequence: &mut i64) -> Result<i64, ShardError> {
    *sequence = sequence
        .checked_add(1)
        .ok_or_else(|| ShardError::internal("邮件编号已用尽"))?;
    Ok(*sequence)
}

impl ShardWorker {
    pub(super) fn mail_row(&self, uid: &str) -> Result<Option<Vec<MailItem>>, ShardError> {
        let Some(store) = self.store.as_ref() else {
            return Err(ShardError::unavailable("邮件存储需要分片持久化"));
        };
        let bytes = store
            .aux_get(&inbox_key(uid))
            .map_err(anyhow_to_shard)?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        if bytes.first() == Some(&b'{') {
            let row: ReceiptInbox<Vec<MailItem>> = decode_mail(&bytes)?;
            if row.version != 1 {
                return Err(ShardError::internal(
                    "unsupported mail inbox version".to_owned(),
                ));
            }
            let receipts = self
                .mail_claim_receipts(uid)?
                .ok_or_else(|| ShardError::internal("missing mail claim receipts".to_owned()))?;
            let mut inbox = row.inbox;
            let mut matched = 0;
            for mail in &mut inbox {
                if let Some(&received) = receipts.get(&mail.mail_id) {
                    if mail.receive_at != -1 || mail.is_survey() {
                        return Err(ShardError::internal(
                            "inconsistent mail claim receipt".to_owned(),
                        ));
                    }
                    mail.receive_at = received;
                    mail.state = 1;
                    matched += 1;
                }
            }
            if matched != receipts.len() {
                return Err(ShardError::internal(
                    "orphaned mail claim receipt".to_owned(),
                ));
            }
            return Ok(Some(inbox));
        }
        decode_mail(&bytes).map(Some)
    }

    fn mail_ensure_row(&mut self, uid: &str, now: i64) -> Result<Vec<MailItem>, ShardError> {
        let list = match self.mail_row(uid)? {
            Some(list) => list,
            None => self.mail_seed_row(uid, now)?,
        };
        self.refresh_collection(uid, now)?;
        let mut list = self.mail_deliver_collection_refunds(uid, list)?;
        self.resolve_mail_archive(uid, &mut list)?;
        Ok(list)
    }

    fn resolve_mail_archive(&mut self, uid: &str, list: &mut [MailItem]) -> Result<(), ShardError> {
        if list.is_empty() {
            return Ok(());
        }
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        let birthday = player
            .get_i64(&["status", "birthday", "month"])
            .zip(player.get_i64(&["status", "birthday", "day"]));
        let registered_at = player.get_i64_or_zero(&["status", "registerTs"]);
        for item in list.iter_mut().filter(|item| item.archive_extra.is_none()) {
            if let Some(archive) =
                mail::archive_for_delivery(&package, birthday, registered_at, item)
            {
                item.collection_id.clone_from(&archive.id);
                if archive.kind == 1 {
                    item.archive_extra = Some(archive);
                }
            }
        }
        Ok(())
    }

    fn mail_claim_receipts(&self, uid: &str) -> Result<Option<BTreeMap<i64, i64>>, ShardError> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| ShardError::internal("mail store not available".to_owned()))?;
        let bytes = store
            .aux_get(&format!("{MAIL_RECEIPTS_PREFIX}{uid}"))
            .map_err(anyhow_to_shard)?;
        match bytes {
            Some(bytes) => decode_mail(&bytes),
            None => Ok(None),
        }
    }

    fn mail_sequence(&self) -> Result<i64, ShardError> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        let sequence = store
            .aux_get(MAIL_SEQ_KEY)
            .map_err(anyhow_to_shard)?
            .map(|bytes| dtnext_json::from_slice::<i64>(&bytes))
            .transpose()
            .map_err(|err| ShardError::internal(format!("decode mail sequence: {err}")))?;
        Ok(sequence.unwrap_or_default().max(FIRST_MAIL_ID - 1))
    }

    fn mail_prepare_seed(
        &self,
        uid: &str,
        now: i64,
        next: &mut i64,
    ) -> Result<Vec<MailItem>, ShardError> {
        let mut list = Vec::with_capacity(self.resources.mail_seed.len());
        for template in &self.resources.mail_seed {
            list.push(MailItem::from_template(
                uid,
                next_mail_id(next)?,
                template,
                now,
            ));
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
        let mut rows = inbox_rows(uid, list)?;
        if let Some(sequence) = sequence {
            rows.push((MAIL_SEQ_KEY.to_owned(), encode_mail(&sequence)?));
        }
        rows.extend(extra_rows);
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?
            .commit_aux_only(uid, &rows, &[])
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
        let mut next = self
            .mail_sequence()?
            .max(list.iter().map(|mail| mail.mail_id).max().unwrap_or(0));
        for refund in refunds {
            let id = next_mail_id(&mut next)?;
            let template = dtnext_rules::mail::MailTemplate {
                mail_type: dtnext_rules::mail::TYPE_FROM_SYSTEM.to_owned(),
                from: dtnext_rules::mail::RHODES_ISLAND_SENDER_ID.to_owned(),
                subject: format!("{}积分折返", refund.name),
                content: "活动超出上限的积分已按 1:20 兑换为龙门币。".to_owned(),
                items: vec![dtnext_rules::mail::MailReward::new(
                    "4001",
                    refund.count,
                    "GOLD",
                )],
                ..Default::default()
            };
            list.push(MailItem::from_template(
                uid,
                id,
                &template,
                refund.created_at,
            ));
        }

        let mut rows = inbox_rows(uid, &list)?;
        rows.push((MAIL_SEQ_KEY.to_owned(), encode_mail(&next)?));
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        store
            .commit_player_aux(
                uid,
                &mut self.players.get_mut(uid).expect("prepared player").player,
                &mut prepared,
                &rows,
            )
            .map_err(anyhow_to_shard)?;
        self.invalidate_mail_meta(uid);
        self.players
            .get_mut(uid)
            .expect("player was prepared")
            .publish_state(prepared);
        Ok(list)
    }

    pub(super) fn mail_meta(&mut self, uid: &str, now: i64) -> ShardResult {
        let cached = self
            .players
            .get(uid)
            .and_then(|player| player.mail_meta_cache.as_ref())
            .filter(|cache| cache.from <= now && cache.until.is_none_or(|until| now < until))
            .map(|cache| cache.bytes.clone());
        let list = if let Some(bytes) = cached {
            self.refresh_collection(uid, now)?;
            let live = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
            if !dtnext_rules::mission::collection::has_pending_refunds(live) {
                return Ok(ShardReply::plain(bytes));
            }
            let list = self.mail_row(uid)?.unwrap_or_default();
            self.mail_deliver_collection_refunds(uid, list)?
        } else {
            self.mail_ensure_row(uid, now)?
        };
        let (meta, from, until) = mail::meta_window(&list, now, self.resources.package.as_deref());
        let payload = serde_json::json!({ "result": meta });
        let bytes = serde_json::to_vec(&payload)
            .map_err(|err| ShardError::internal(format!("encode mail meta: {err}")))?;
        let bytes = Bytes::from(bytes);
        if bytes.len() <= 16 * 1024 {
            if let Some(player) = self.players.get_mut(uid) {
                player.mail_meta_cache = Some(CachedMailMeta {
                    from,
                    until,
                    bytes: bytes.clone(),
                });
            }
        }
        Ok(ShardReply::plain(bytes))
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
        let out = mail::mailbox(list, mail_ids, sys_mail_ids, survey_mail_ids, now);
        let surveys: Vec<_> = out.iter().filter_map(MailItem::as_survey_item).collect();
        let package = self.resources.package.as_deref();
        let normal: Vec<_> = out
            .into_iter()
            .filter(|mail| !mail.is_survey())
            .map(|mut mail| {
                if mail.ty == dtnext_rules::mail::TYPE_FROM_SYSTEM {
                    let sender = system_sender(package, &mail.from);
                    if sender != mail.from {
                        mail.from = sender.to_owned();
                    }
                }
                mail.archive_extra = None;
                for item in &mut mail.items {
                    item.expires_at = None;
                }
                mail
            })
            .collect();
        let normal = serde_json::to_vec(&normal)
            .map_err(|err| ShardError::internal(format!("encode mail box: {err}")))?;
        let surveys = serde_json::to_vec(&surveys)
            .map_err(|err| ShardError::internal(format!("encode survey mail box: {err}")))?;
        Ok(ShardReply::plain(response::list_mail_box_body(
            &normal,
            &surveys,
            EMPTY_DELTA,
        )))
    }

    pub(super) fn mail_receive(
        &mut self,
        uid: &str,
        now: i64,
        mail_id: i64,
        request_type: Option<&str>,
    ) -> ShardResult {
        let mut list = self.mail_ensure_row(uid, now)?;
        let previous = Self::mail_collection_history(
            &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player,
            &list,
        );
        let claim = mail::receive(&mut list, mail_id, request_type, now);
        if claim.claims.is_empty() {
            return Ok(ShardReply::plain(response::receive_mail_body(
                0,
                b"[]",
                EMPTY_DELTA,
            )));
        }
        self.mail_commit(
            uid,
            now,
            &list,
            &list,
            Some(&previous),
            &claim,
            MailReplyKind::Single,
        )
    }

    pub(super) fn mail_receive_all(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let mut list = self.mail_ensure_row(uid, now)?;
        let previous = Self::mail_collection_history(
            &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player,
            &list,
        );
        let claim = mail::receive_all(
            &mut list,
            mail_ids,
            sys_mail_ids,
            survey_mail_ids,
            now,
            self.resources.package.as_deref(),
        );
        if claim.claims.is_empty() {
            return Ok(ShardReply::plain(response::receive_all_mail_body(
                b"[]",
                EMPTY_DELTA,
            )));
        }
        self.mail_commit(
            uid,
            now,
            &list,
            &list,
            Some(&previous),
            &claim,
            MailReplyKind::Batch,
        )
    }

    pub(super) fn mail_remove_all(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut remaining = list.clone();
        if mail::remove_all_received(&mut remaining, mail_ids, sys_mail_ids, survey_mail_ids) > 0 {
            return self.mail_commit(
                uid,
                now,
                &remaining,
                &list,
                None,
                &dtnext_rules::mail::MailClaim::default(),
                MailReplyKind::Remove,
            );
        }
        Ok(ShardReply::plain(response::remove_all_received_mail_body(
            EMPTY_DELTA,
        )))
    }

    /// 只认真实已领取的盖戳邮件，不从展示目录或只读状态推断收藏。
    fn mail_collection_history(player: &mut PlayerState, list: &[MailItem]) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        if let Some(serde_json::Value::Array(history)) =
            player.get(&["dnExt", "mailCollection", "collections"])
        {
            ids.extend(history.into_iter().filter_map(|value| match value {
                serde_json::Value::String(id) if !id.is_empty() => Some(id),
                _ => None,
            }));
        }
        ids.extend(
            list.iter()
                .filter(|mail| !mail.is_survey() && mail.receive_at >= 0)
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
        if let Some(serde_json::Value::Object(rows)) = previous {
            for (id, row) in rows {
                if owned.contains(&id) {
                    if let Ok(entry) =
                        serde_json::from_value::<dtnext_rules::mail::MailArchiveItem>(row)
                    {
                        if entry.matches(&id) {
                            entries.insert(id, entry);
                        }
                    }
                }
            }
        }
        for mail in list {
            if mail.is_survey() || mail.receive_at < 0 {
                continue;
            }
            if let Some(entry) = mail.archive_extra.as_ref().filter(|entry| {
                owned.contains(&mail.collection_id) && entry.matches(&mail.collection_id)
            }) {
                entries
                    .entry(entry.id.clone())
                    .or_insert_with(|| entry.clone());
            }
        }
        entries
    }

    /// 邮箱与玩家奖励必须在同一事务中落盘，避免中途退出导致重复领取。
    fn mail_commit(
        &mut self,
        uid: &str,
        now: i64,
        inbox: &[MailItem],
        archive_source: &[MailItem],
        previous: Option<&BTreeSet<String>>,
        claim: &dtnext_rules::mail::MailClaim,
        kind: MailReplyKind,
    ) -> ShardResult {
        let package = self.resources.package.clone();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let history = Self::mail_collection_history(&mut prepared, archive_source);
        let newly_unlocked = history.difference(previous.unwrap_or(&history));
        let notices = dtnext_rules::system_push::RequestNotices::capture(&mut prepared);
        let outcome = if claim.items.is_empty() {
            dtnext_rules::grant::GrantOutcome::default()
        } else {
            dtnext_rules::mail::grant_claim_rewards(
                &mut prepared,
                package
                    .as_deref()
                    .ok_or_else(|| ShardError::unavailable("内容包未加载，无法领取附件"))?,
                now,
                &claim.items,
            )
            .map_err(ShardError::from)?
        };
        if !history.is_empty() {
            prepared
                .set_value(
                    &["dnExt", "mailCollection", "collections"],
                    serde_json::json!(history),
                )
                .map_err(anyhow_to_shard)?;
        }
        if matches!(kind, MailReplyKind::Batch) && !claim.batch_rows.is_empty() {
            let rows: Vec<_> = claim.batch_rows.iter().rev().take(1000).collect();
            dtnext_rules::ext::ext_set(
                &mut prepared,
                &["playerJourney", "mailBatch"],
                serde_json::json!({"at": now, "rows": rows}),
            )?;
        }
        let extra = Self::mail_collection_extra(&mut prepared, archive_source, &history);
        if !extra.is_empty() {
            prepared
                .set_value(
                    &["dnExt", "mailCollection", "extra"],
                    serde_json::json!(extra),
                )
                .map_err(anyhow_to_shard)?;
        }
        // 普通附件仍按 type+id 聚合；干员保留逐次 charGet，不能把获取明细合并掉。
        let mut reward_items: Vec<serde_json::Value> =
            Vec::with_capacity(outcome.reward_items.len());
        for item in outcome.reward_items {
            if item.get("charGet").is_some_and(serde_json::Value::is_null) {
                if let Some(existing) = reward_items.iter_mut().find(|existing| {
                    existing.get("type") == item.get("type")
                        && existing.get("id") == item.get("id")
                        && existing
                            .get("charGet")
                            .is_some_and(serde_json::Value::is_null)
                }) {
                    existing["count"] = serde_json::json!(
                        existing["count"]
                            .as_i64()
                            .unwrap_or(0)
                            .saturating_add(item["count"].as_i64().unwrap_or(0))
                    );
                    continue;
                }
            }
            reward_items.push(item);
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
        let mut messages = notices.take(&mut staged.player)?;
        messages.extend(self.reward_notices(uid, &mut staged.player, now)?);
        messages.extend(newly_unlocked.map(|id| {
            serde_json::json!({
                "path": "unlockMailCollection", "payload": { "collectionId": id },
            })
        }));
        let mut reply = ShardReply::plain(encoded);
        reply.attach_pushes(messages, true)?;
        let rows = if matches!(kind, MailReplyKind::Remove) {
            inbox_rows(uid, inbox)?
        } else if let Some(mut receipts) = self.mail_claim_receipts(uid)? {
            receipts.extend(claim.claims.iter().copied());
            vec![(
                format!("{MAIL_RECEIPTS_PREFIX}{uid}"),
                encode_mail(&receipts)?,
            )]
        } else {
            inbox_rows(uid, inbox)?
        };
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        store
            .commit_player_aux(
                uid,
                &mut self.players.get_mut(uid).expect("prepared player").player,
                &mut staged.player,
                &rows,
            )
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
        Ok(reply)
    }

    pub(super) fn mail_collection_snapshot(&mut self, uid: &str) -> ShardResult {
        let mut inbox = if self.store.is_some() {
            self.mail_row(uid)?.unwrap_or_default()
        } else {
            Vec::new()
        };
        self.resolve_mail_archive(uid, &mut inbox)?;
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
        Ok(ShardReply::plain(body))
    }
}
