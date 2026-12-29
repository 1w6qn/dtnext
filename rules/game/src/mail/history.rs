use super::{MailArchiveItem, MailReward, RHODES_ISLAND_SENDER_ID, archive_catalog};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opening {
    start: i64,
    end: i64,
    expire_days: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveRule {
    prefix: String,
    expire_days: Option<i64>,
    eligibility: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoricalTemplate {
    key: String,
    subject: String,
    content: String,
    history_date: String,
    eligibility: String,
    expire_days: Option<i64>,
    items: Vec<HistoricalReward>,
    #[serde(default)]
    sender_id: String,
    #[serde(default)]
    historical_sender: String,
    #[serde(default)]
    information_only: bool,
}

#[derive(Deserialize)]
struct HistoricalReward {
    id: String,
    count: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Communications {
    expire_days: i64,
    common: Vec<HistoricalReward>,
    material_count: i64,
    include_guest_through: usize,
    issues: Vec<(String, String)>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryData {
    opening: Opening,
    archive_rules: Vec<ArchiveRule>,
    ap_items: BTreeMap<i64, Vec<String>>,
    templates: Vec<HistoricalTemplate>,
    communications: Communications,
}

fn data() -> &'static HistoryData {
    static DATA: OnceLock<HistoryData> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../data/mail.json"))
            .expect("invalid authored historical mail data")
    })
}

pub(super) fn opening_registration(registered_at: i64) -> bool {
    (data().opening.start..data().opening.end).contains(&registered_at)
}

pub(super) fn historical_ap(id: &str) -> Option<i64> {
    data()
        .ap_items
        .iter()
        .find_map(|(ap, ids)| ids.iter().any(|item| item == id).then_some(*ap))
}

pub fn archive_entry(package: &Package, id: &str) -> Option<MailArchiveItem> {
    archive_catalog(package).ok()?
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .cloned()
}

fn archive_rule(entry: &MailArchiveItem) -> Option<&'static ArchiveRule> {
    data()
        .archive_rules
        .iter()
        .filter(|rule| entry.id.starts_with(&rule.prefix))
        .max_by_key(|rule| rule.prefix.len())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateRow {
    pub key: String,
    pub subject: String,
    pub content: String,
    pub sender_id: String,
    pub history_date: String,
    pub history_at: Option<i64>,
    pub eligibility: String,
    pub expire_days: Option<i64>,
    pub collection_id: String,
    pub items: Vec<MailReward>,
    pub historical_sender: String,
    pub information_only: bool,
}

impl TemplateRow {
    fn from_archive(entry: &MailArchiveItem) -> Self {
        let rule = archive_rule(entry);
        let (expire_days, eligibility) = if entry.kind == 2 {
            (
                Some(data().opening.expire_days),
                "公测首登窗口，入职后连续七日",
            )
        } else if let Some(rule) = rule {
            (rule.expire_days, rule.eligibility.as_str())
        } else {
            (
                None,
                "历史公开资格与领取期限未完整核实，不据此推定个人已领取",
            )
        };
        Self {
            key: entry.id.clone(),
            subject: entry.title.clone(),
            content: entry.content.clone(),
            sender_id: entry.sender_id.clone(),
            history_at: (entry.display_receive_ts > 0).then_some(entry.display_receive_ts),
            history_date: match entry.kind {
                1 => format!("{}年博士生日", entry.year),
                2 => format!("公测首登后第{}日", entry.date_delta + 1),
                _ => String::new(),
            },
            eligibility: eligibility.to_owned(),
            expire_days,
            collection_id: entry.id.clone(),
            items: entry.reward_list.clone(),
            historical_sender: entry.sender_id.clone(),
            information_only: false,
        }
    }
}

pub fn manual_templates(package: &Package) -> RuleResult<Vec<TemplateRow>> {
    let mut rows: Vec<_> = archive_catalog(package)?
        .entries
        .iter()
        .map(TemplateRow::from_archive)
        .collect();
    let raw_item = |item: &HistoricalReward| {
        let kind = super::reward_kind(package, &item.id).unwrap_or_else(|| "NONE".to_owned());
        MailReward::new(&item.id, item.count, kind)
    };
    rows.extend(data().templates.iter().map(|entry| {
        let items: Vec<_> = entry.items.iter().map(&raw_item).collect();
        TemplateRow {
            key: entry.key.clone(),
            subject: entry.subject.clone(),
            content: entry.content.clone(),
            sender_id: if entry.sender_id.is_empty() {
                RHODES_ISLAND_SENDER_ID.to_owned()
            } else {
                entry.sender_id.clone()
            },
            history_date: entry.history_date.clone(),
            history_at: None,
            eligibility: entry.eligibility.clone(),
            expire_days: entry.expire_days,
            collection_id: String::new(),
            information_only: entry.information_only || items.iter().any(|item| item.ty == "NONE"),
            items,
            historical_sender: entry.historical_sender.clone(),
        }
    }));
    let communication = &data().communications;
    rows.extend(
        communication
            .issues
            .iter()
            .enumerate()
            .map(|(i, (date, material))| {
                let issue = i + 1;
                let mut items: Vec<_> = communication.common.iter().map(&raw_item).collect();
                items.push(raw_item(&HistoricalReward {
                    id: material.clone(),
                    count: communication.material_count,
                }));
                TemplateRow {
                    key: format!("dev-news-{issue:02}"),
                    subject: format!("制作组通讯#{issue:02}"),
                    content: "历史公告摘要：制作组通讯纪念赠礼。".to_owned(),
                    sender_id: RHODES_ISLAND_SENDER_ID.to_owned(),
                    history_date: date.clone(),
                    history_at: None,
                    historical_sender: String::new(),
                    eligibility: if issue <= communication.include_guest_through {
                        "发放前已创建角色（含游客）"
                    } else {
                        "发放前已创建角色"
                    }
                    .to_owned(),
                    expire_days: Some(communication.expire_days),
                    collection_id: String::new(),
                    information_only: items.iter().any(|item| item.ty == "NONE"),
                    items,
                }
            }),
    );
    Ok(rows)
}

/// The fullmax template is an explicit fictional history, not an official import.
/// Only fixed-date, publicly obtainable stamped mail and eligible opening rewards
/// are represented; unknown individual CDK/callback/birthday eligibility is not inferred.
pub fn seed_template_archive(
    state: &mut PlayerState,
    package: &Package,
    registered_at: i64,
    now: i64,
) -> RuleResult {
    let catalog = archive_catalog(package)?;
    if catalog.opens_at <= 0 || now < catalog.opens_at {
        return Ok(());
    }
    let ids: Vec<_> = catalog
        .entries
        .iter()
        .filter(|entry| match entry.kind {
            0 => {
                entry.display_receive_ts >= registered_at
                    && entry.display_receive_ts <= now
                    && archive_rule(entry).is_some_and(|rule| rule.expire_days.is_some())
            }
            2 => {
                opening_registration(registered_at)
                    && registered_at.saturating_add(entry.date_delta * 86_400) <= now
            }
            _ => false,
        })
        .map(|entry| entry.id.as_str())
        .collect();
    if !ids.is_empty() {
        state.set_value(&["dnExt", "mailCollection", "collections"], json!(ids))?;
    }
    Ok(())
}
