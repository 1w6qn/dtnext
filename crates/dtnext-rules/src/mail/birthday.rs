use super::{MailArchiveItem, MailItem, MailReward};
use dtnext_data::Package;
use dtnext_rules_core::{
    calendar::civil_from_days, gamedata, reset::GAME_RESET_UTC_OFFSET_SECONDS,
    reward::item_type_name, tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE},
};

const ARCHIVE_TYPE: &str = "enum__Torappu_MailArchiveItemType";

struct BirthdayMailRows(Vec<MailArchiveItem>);

fn birthday_mail_rows(package: &Package) -> std::sync::Arc<BirthdayMailRows> {
    package.cached_projection(|| {
        let rows = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)
            .and_then(|root| root.table("MailArchiveData"))
            .and_then(|archive| archive.list("MailArchiveInfoDict"));
        BirthdayMailRows(dtnext_data::record::key_values(rows).filter_map(|(id, row)| {
            let kind = row.i64("Type")?;
            if package.enum_name(ARCHIVE_TYPE, kind) != Some("BIRTHDAY")
                || row.nonempty_str("Id") != Some(id)
            {
                return None;
            }
            let list = row.list("RewardList")?;
            let reward_list: Vec<_> = list.records().filter_map(|item| {
                let kind = item_type_name(package, item.i64("Type")?);
                let count = item.i64("Count").filter(|&count| count > 0)?;
                (kind != "NONE").then_some(MailReward::new(item.nonempty_str("Id")?, count, kind))
            }).collect();
            if reward_list.is_empty() || reward_list.len() != list.len() {
                return None;
            }
            Some(MailArchiveItem {
                id: id.to_owned(),
                kind,
                sort_id: row.i64_or_zero("SortId"),
                display_receive_ts: row.i64_or_zero("DisplayReceiveTs"),
                year: row.i64("Year").filter(|&year| year > 0)?,
                date_delta: row.i64_or_zero("DateDelta"),
                sender_id: row.nonempty_str("SenderId")?.to_owned(),
                title: row.nonempty_str("Title")?.to_owned(),
                content: row.nonempty_str("Content")?.to_owned(),
                reward_list,
            })
        }).collect())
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

fn same_rewards(expected: &[MailReward], delivered: &[MailReward]) -> bool {
    if expected.len() != delivered.len() {
        return false;
    }
    let mut expected: Vec<_> = expected.iter().collect();
    let mut delivered: Vec<_> = delivered.iter().collect();
    let order = |a: &&MailReward, b: &&MailReward| {
        (&a.id, &a.ty, a.count).cmp(&(&b.id, &b.ty, b.count))
    };
    expected.sort_unstable_by(order);
    delivered.sort_unstable_by(order);
    expected == delivered
}

/// Bind an actual inbox delivery to its original annual archive identity.
/// Archive rows describe attachments, not when an envelope or a consumable expires.
pub fn birthday_archive_for_delivery(
    package: &Package, birthday: (i64, i64), mail: &MailItem,
) -> Option<MailArchiveItem> {
    if mail.is_survey() || mail.create_at <= 0 {
        return None;
    }
    let days = mail.create_at.checked_add(GAME_RESET_UTC_OFFSET_SECONDS)?.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    if birthday_in_year(package, year, birthday.0, birthday.1) != Some((month, day)) {
        return None;
    }
    let rows = birthday_mail_rows(package);
    let mut matching = rows.0.iter().filter(|row| {
        row.year == year && row.sender_id == mail.from && row.title == mail.subject
            && row.content == mail.content && same_rewards(&row.reward_list, &mail.items)
    });
    let mut archive = matching.next()?.clone();
    if matching.next().is_some() || (!mail.collection_id.is_empty() && mail.collection_id != archive.id) {
        return None;
    }
    if archive.display_receive_ts <= 0 {
        archive.display_receive_ts = mail.create_at;
    }
    Some(archive)
}
