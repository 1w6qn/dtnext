use super::history::opening_registration;
use super::{MailArchiveItem, MailItem, MailReward};
use dtnext_data::Package;
use dtnext_rules_core::{
    calendar::civil_from_days,
    gamedata,
    reset::GAME_RESET_UTC_OFFSET_SECONDS,
    reward::item_type_name,
    tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE},
};

const ARCHIVE_TYPE: &str = "enum__Torappu_MailArchiveItemType";

pub struct MailArchiveCatalog {
    pub entries: Vec<MailArchiveItem>,
    pub opens_at: i64,
}

pub fn archive_catalog(package: &Package) -> std::sync::Arc<MailArchiveCatalog> {
    package.cached_projection(|| {
        let archive = package
            .root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)
            .and_then(|root| root.table("MailArchiveData"));
        let opens_at = archive
            .as_ref()
            .and_then(|a| a.table("ConstData"))
            .and_then(|row| row.i64("FuncOpenTs"))
            .unwrap_or_default();
        let rows = archive.and_then(|archive| archive.list("MailArchiveInfoDict"));
        let mut entries: Vec<_> = dtnext_data::record::key_values(rows)
            .filter_map(|(id, row)| {
                let kind = row.i64_or_zero("Type");
                if !matches!(
                    package.enum_name(ARCHIVE_TYPE, kind),
                    Some("NORMAL" | "BIRTHDAY" | "OPEN_SERVER")
                ) || row.nonempty_str("Id") != Some(id)
                {
                    return None;
                }
                let list = row.list("RewardList");
                let reward_list: Vec<_> = list
                    .as_ref()
                    .into_iter()
                    .flat_map(|list| list.records())
                    .filter_map(|item| {
                        let kind = item_type_name(package, item.i64_or_zero("Type"));
                        let count = item.i64("Count").filter(|&count| count > 0)?;
                        (kind != "NONE").then_some(MailReward::new(
                            item.nonempty_str("Id")?,
                            count,
                            kind,
                        ))
                    })
                    .collect();
                if list
                    .as_ref()
                    .is_some_and(|list| reward_list.len() != list.len())
                {
                    return None;
                }
                Some(MailArchiveItem {
                    id: id.to_owned(),
                    kind,
                    sort_id: row.i64_or_zero("SortId"),
                    display_receive_ts: row.i64_or_zero("DisplayReceiveTs"),
                    year: row.i64_or_zero("Year"),
                    date_delta: row.i64_or_zero("DateDelta"),
                    sender_id: row.nonempty_str("SenderId")?.to_owned(),
                    title: row.nonempty_str("Title")?.to_owned(),
                    content: row.str("Content").unwrap_or_default().to_owned(),
                    reward_list,
                })
            })
            .collect();
        entries.sort_by(|a, b| (a.sort_id, &a.id).cmp(&(b.sort_id, &b.id)));
        MailArchiveCatalog { entries, opens_at }
    })
}
fn birthday_in_year(package: &Package, year: i64, month: i64, day: i64) -> Option<(i64, i64)> {
    if !crate::birthday::valid_birthday(month, day) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    if (month, day) != (2, 29) || leap {
        return Some((month, day));
    }
    let constants = gamedata::root(package)?;
    let substitute = (
        constants.i64("LeapBirthdayRewardMonth")?,
        constants.i64("LeapBirthdayRewardDay")?,
    );
    (substitute != (2, 29) && crate::birthday::valid_birthday(substitute.0, substitute.1))
        .then_some(substitute)
}

pub(super) fn same_rewards(expected: &[MailReward], delivered: &[MailReward]) -> bool {
    if expected.len() != delivered.len() {
        return false;
    }
    let mut expected: Vec<_> = expected.iter().collect();
    let mut delivered: Vec<_> = delivered.iter().collect();
    let order =
        |a: &&MailReward, b: &&MailReward| (&a.id, &a.ty, a.count).cmp(&(&b.id, &b.ty, b.count));
    expected.sort_unstable_by(order);
    delivered.sort_unstable_by(order);
    expected.iter().zip(&delivered).all(|(a, b)| {
        (a.id.as_str(), a.ty.as_str(), a.count) == (b.id.as_str(), b.ty.as_str(), b.count)
    })
}

/// Bind an actual inbox delivery to its original annual archive identity.
/// Archive rows describe attachments, not when an envelope or a consumable expires.
pub fn birthday_archive_for_delivery(
    package: &Package,
    birthday: (i64, i64),
    mail: &MailItem,
) -> Option<MailArchiveItem> {
    if mail.is_survey() || mail.create_at <= 0 {
        return None;
    }
    let days = mail
        .create_at
        .checked_add(GAME_RESET_UTC_OFFSET_SECONDS)?
        .div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    if birthday_in_year(package, year, birthday.0, birthday.1) != Some((month, day)) {
        return None;
    }
    let rows = archive_catalog(package);
    let mut matching = rows.entries.iter().filter(|row| {
        row.kind == 1
            && row.year == year
            && row.sender_id == mail.from
            && row.title == mail.subject
            && row.content == mail.content
            && same_rewards(&row.reward_list, &mail.items)
    });
    let mut archive = matching.next()?.clone();
    if matching.next().is_some()
        || (!mail.collection_id.is_empty() && mail.collection_id != archive.id)
    {
        return None;
    }
    if archive.display_receive_ts <= 0 {
        archive.display_receive_ts = mail.create_at;
    }
    Some(archive)
}

fn local_day(ts: i64) -> i64 {
    ts.saturating_add(GAME_RESET_UTC_OFFSET_SECONDS)
        .div_euclid(86_400)
}

pub fn archive_for_delivery(
    package: &Package,
    birthday: Option<(i64, i64)>,
    registered_at: i64,
    mail: &MailItem,
) -> Option<MailArchiveItem> {
    if mail.is_survey() || mail.create_at <= 0 {
        return None;
    }
    if let Some(entry) =
        birthday.and_then(|birthday| birthday_archive_for_delivery(package, birthday, mail))
    {
        return Some(entry);
    }
    let catalog = archive_catalog(package);
    let mut matches = catalog.entries.iter().filter(|entry| {
        let date_matches = match entry.kind {
            0 => {
                entry.display_receive_ts > 0
                    && local_day(entry.display_receive_ts) == local_day(mail.create_at)
            }
            2 => {
                opening_registration(registered_at)
                    && local_day(mail.create_at) == local_day(registered_at) + entry.date_delta
            }
            _ => false,
        };
        date_matches && entry.matches_delivery(mail)
    });
    let entry = matches.next()?.clone();
    if matches.next().is_some()
        || (!mail.collection_id.is_empty() && mail.collection_id != entry.id)
    {
        return None;
    }
    Some(entry)
}

impl MailArchiveItem {
    pub fn matches_delivery(&self, mail: &MailItem) -> bool {
        self.sender_id == mail.from
            && self.title == mail.subject
            && self.content.replace("\r\n", "\n") == mail.content.replace("\r\n", "\n")
            && same_rewards(&self.reward_list, &mail.items)
    }
}

use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// A separately supplied, authorized native getList contains actual archive
/// receipts, never a public catalog. It cannot create mail or grant rewards.
pub fn merge_archive_snapshot(state: &mut PlayerState, snapshot: &Value) -> RuleResult {
    let ids = snapshot
        .get("collections")
        .and_then(Value::as_array)
        .or_bad_request("邮件夹快照缺少 collections")?;
    let extra = snapshot
        .get("extra")
        .and_then(Value::as_array)
        .or_bad_request("邮件夹快照缺少 extra")?;
    RuleError::reject_if(
        ids.len() > 10_000 || extra.len() > ids.len(),
        "邮件夹快照条目无效",
    )?;
    let mut received = BTreeSet::new();
    for id in ids {
        let id = id
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
            .or_bad_request("邮件夹编号无效")?;
        RuleError::reject_if(!received.insert(id.to_owned()), "邮件夹编号重复")?;
    }
    let mut dynamic = BTreeMap::new();
    for value in extra {
        let entry: MailArchiveItem = serde_json::from_value(value.clone())
            .map_err(|_| RuleError::bad_request("邮件夹附加记录无效"))?;
        RuleError::reject_if(
            !received.contains(&entry.id)
                || !entry.matches(&entry.id)
                || dynamic.contains_key(&entry.id),
            "邮件夹附加记录没有对应的实际领取编号",
        )?;
        dynamic.insert(entry.id.clone(), entry);
    }
    merge_receipts(state, received, dynamic)
}

/// Replacing an imported player snapshot must not discard the local mailbox's
/// durable historical receipts, including receipts after archive envelopes were removed.
pub fn preserve_local_archive(state: &mut PlayerState, previous: &Value) -> RuleResult {
    let ids: BTreeSet<String> = previous
        .pointer("/dnExt/mailCollection/collections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    let extra: BTreeMap<String, MailArchiveItem> = previous
        .pointer("/dnExt/mailCollection/extra")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| {
            let entry: MailArchiveItem = serde_json::from_value(value.clone()).ok()?;
            (ids.contains(id) && entry.matches(id)).then(|| (id.clone(), entry))
        })
        .collect();
    merge_receipts(state, ids, extra)
}

fn merge_receipts(
    state: &mut PlayerState,
    mut ids: BTreeSet<String>,
    mut extra: BTreeMap<String, MailArchiveItem>,
) -> RuleResult {
    if let Some(Value::Array(existing)) = state.get(&["dnExt", "mailCollection", "collections"]) {
        ids.extend(
            existing
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
        );
    }
    if let Some(Value::Object(existing)) = state.get(&["dnExt", "mailCollection", "extra"]) {
        for (id, row) in existing {
            if let Ok(entry) = serde_json::from_value::<MailArchiveItem>(row) {
                if ids.contains(&id) && entry.matches(&id) {
                    extra.entry(id).or_insert(entry);
                }
            }
        }
    }
    if !ids.is_empty() {
        state.set_value(&["dnExt", "mailCollection", "collections"], json!(ids))?;
    }
    if !extra.is_empty() {
        state.set_value(&["dnExt", "mailCollection", "extra"], json!(extra))?;
    }
    Ok(())
}
