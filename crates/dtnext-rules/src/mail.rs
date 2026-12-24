// 邮件元信息的创建时间字段为 createTime，邮件本体为 createAt。

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{GACHA_TABLE, ITEM_TABLE};
use serde::{Deserialize, Serialize};

mod archive;
pub use archive::{merge_archive_snapshot, preserve_local_archive};
mod history;
pub use archive::{MailArchiveCatalog, archive_catalog, archive_for_delivery};
pub use history::{archive_entry, manual_templates, seed_template_archive};

pub const TYPE_FROM_PERSON: &str = "FROM_PERSON";
pub const TYPE_FROM_SYSTEM: &str = "FROM_SYSTEM";
pub const TYPE_SURVEY: &str = "SURVEY";
/// MailSenderData.SenderDict 中的罗德岛资源 ID，不是展示文案。
pub const RHODES_ISLAND_SENDER_ID: &str = "rhodes_island";

pub const DEFAULT_EXPIRE_SECS: i64 = 30 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailReward {
    #[serde(rename = "type", alias = "itemType")]
    pub ty: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

impl MailReward {
    pub fn new(id: impl Into<String>, count: i64, item_type: impl Into<String>) -> Self {
        Self {
            ty: item_type.into(),
            id: id.into(),
            count,
            expires_at: None,
        }
    }
}

/// MailStyle.route 内部存枚举名，线上发送序号。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailStyle {
    #[serde(
        default = "default_route",
        serialize_with = "ser_mail_route",
        deserialize_with = "de_mail_route"
    )]
    pub route: String,
    #[serde(default)]
    pub banner: String,
}

fn default_route() -> String {
    "NORMAL".to_string()
}

impl Default for MailStyle {
    fn default() -> Self {
        Self {
            route: default_route(),
            banner: String::new(),
        }
    }
}

/// MailItem.type 和 MailMetaInfo.type 缺少 StringEnumConverter，Newtonsoft 默认写序号。
fn mail_type_ordinal(raw: &str) -> i64 {
    match raw.trim() {
        TYPE_FROM_PERSON => 0,
        TYPE_SURVEY => 2,
        TYPE_FROM_SYSTEM | "" => 1,
        other => other.parse::<i64>().unwrap_or(1),
    }
}

fn mail_type_name(code: i64) -> &'static str {
    match code {
        0 => TYPE_FROM_PERSON,
        2 => TYPE_SURVEY,
        _ => TYPE_FROM_SYSTEM,
    }
}

/// MailRoute 的线上序号（客户端 MailStyle.route 同样没有转换器）。
fn mail_route_ordinal(raw: &str) -> i64 {
    match raw.trim() {
        "TO_MONTHLYSUB" => 1,
        other => other.parse::<i64>().unwrap_or(0),
    }
}

fn mail_route_name(code: i64) -> &'static str {
    if code == 1 { "TO_MONTHLYSUB" } else { "NORMAL" }
}

/// 线上使用序号，种子模板也可填写枚举名。
#[derive(Deserialize)]
#[serde(untagged)]
enum WireEnum {
    Code(i64),
    Name(String),
}

impl WireEnum {
    fn resolve(self, name: fn(i64) -> &'static str) -> String {
        match self {
            Self::Code(code) => name(code).to_owned(),
            Self::Name(raw) => match raw.trim().parse() {
                Ok(code) => name(code).to_owned(),
                Err(_) => raw,
            },
        }
    }
}

fn ser_mail_type<S: serde::Serializer>(value: &str, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_i64(mail_type_ordinal(value))
}

fn de_mail_type<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(WireEnum::deserialize(de)?.resolve(mail_type_name))
}

fn ser_mail_route<S: serde::Serializer>(value: &str, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_i64(mail_route_ordinal(value))
}

fn de_mail_route<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(WireEnum::deserialize(de)?.resolve(mail_route_name))
}

fn ser_archive_kind<S: serde::Serializer>(value: &i64, ser: S) -> Result<S::Ok, S::Error> {
    match value {
        0 => ser.serialize_str("NORMAL"),
        1 => ser.serialize_str("BIRTHDAY"),
        2 => ser.serialize_str("OPEN_SERVER"),
        _ => Err(serde::ser::Error::custom("unknown archive kind")),
    }
}

fn de_archive_kind<'de, D: serde::Deserializer<'de>>(de: D) -> Result<i64, D::Error> {
    let kind = match WireEnum::deserialize(de)? {
        WireEnum::Code(code) => Some(code),
        WireEnum::Name(name) => match name.as_str() {
            "NORMAL" => Some(0),
            "BIRTHDAY" => Some(1),
            "OPEN_SERVER" => Some(2),
            _ => None,
        },
    };
    kind.filter(|value| (0..=2).contains(value))
        .ok_or_else(|| serde::de::Error::custom("unknown archive kind"))
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailArchiveItem {
    pub id: String,
    #[serde(
        rename = "type",
        serialize_with = "ser_archive_kind",
        deserialize_with = "de_archive_kind"
    )]
    pub kind: i64,
    pub sort_id: i64,
    pub display_receive_ts: i64,
    pub year: i64,
    pub date_delta: i64,
    pub sender_id: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub reward_list: Vec<MailReward>,
}

impl MailArchiveItem {
    pub fn matches(&self, collection_id: &str) -> bool {
        !collection_id.is_empty() && self.id == collection_id && (0..=2).contains(&self.kind)
    }
}

/// 一封邮件。uid 为收件人；receive_at == -1 表示未领取（客户端同口径）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailItem {
    pub mail_id: i64,
    /// 问卷可使用独立字符串 id，未指定时取邮件编号。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub survey_mail_id: String,
    #[serde(default)]
    pub platform: i64,
    #[serde(
        rename = "type",
        alias = "mailType",
        serialize_with = "ser_mail_type",
        deserialize_with = "de_mail_type"
    )]
    pub ty: String,
    pub uid: String,
    #[serde(default)]
    pub items: Vec<MailReward>,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub content: String,
    pub create_at: i64,
    #[serde(default)]
    pub expire_at: i64,
    #[serde(default = "unreceived")]
    pub receive_at: i64,
    #[serde(default)]
    pub state: i64,
    #[serde(default)]
    pub style: MailStyle,
    #[serde(default)]
    pub collection_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_extra: Option<MailArchiveItem>,
}

fn unreceived() -> i64 {
    -1
}

impl MailItem {
    pub fn is_survey(&self) -> bool {
        normalize_type(&self.ty) == TYPE_SURVEY
    }

    pub fn survey_id(&self) -> String {
        if self.survey_mail_id.is_empty() {
            self.mail_id.to_string()
        } else {
            self.survey_mail_id.clone()
        }
    }

    /// 原生 ListMailBoxResponse.SurveyItem 投影，不能放进普通 mailList。
    pub fn as_survey_item(&self) -> Option<SurveyItem> {
        self.is_survey().then(|| SurveyItem {
            survey_mail_id: self.survey_id(),
            uid: self.uid.clone(),
            from: self.from.clone(),
            content: self.content.clone(),
            subject: self.subject.clone(),
            create_at: self.create_at,
            expire_at: self.expire_at,
            receive_at: self.receive_at,
            state: self.state,
            ty: self.ty.clone(),
            style: self.style.clone(),
            platform: self.platform,
        })
    }

    pub fn has_attachment(&self) -> bool {
        self.items.iter().any(|item| item.count > 0) && self.receive_at == -1
    }

    /// 非正的 expireAt 表示永久有效。
    pub fn expired(&self, now: i64) -> bool {
        self.expire_at > 0 && self.expire_at <= now
    }

    pub fn from_template(uid: &str, mail_id: i64, template: &MailTemplate, now: i64) -> Self {
        let expire_at = if template.expire_at > 0 {
            template.expire_at
        } else if template.expire_days > 0 {
            now + template.expire_days * 86_400
        } else {
            now + DEFAULT_EXPIRE_SECS
        };
        Self {
            mail_id,
            survey_mail_id: template.survey_mail_id.clone(),
            platform: template.platform,
            ty: normalize_type(&template.mail_type),
            uid: uid.to_string(),
            items: template.items.clone(),
            from: template.from.clone(),
            subject: template.subject.clone(),
            content: template.content.clone(),
            create_at: now,
            expire_at,
            receive_at: -1,
            state: 0,
            style: template.style.clone(),
            collection_id: template.collection_id.clone(),
            archive_extra: template
                .archive_extra
                .as_ref()
                .filter(|entry| entry.matches(&template.collection_id))
                .cloned(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyItem {
    pub survey_mail_id: String,
    pub uid: String,
    pub from: String,
    pub content: String,
    pub subject: String,
    pub create_at: i64,
    pub expire_at: i64,
    pub receive_at: i64,
    pub state: i64,
    #[serde(rename = "type", serialize_with = "ser_mail_type")]
    pub ty: String,
    pub style: MailStyle,
    pub platform: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailMetaInfo {
    pub mail_id: i64,
    #[serde(default)]
    pub survey_mail_id: String,
    #[serde(default)]
    pub state: i64,
    #[serde(rename = "createTime", alias = "createAt", default)]
    pub create_time: i64,
    #[serde(default)]
    pub has_item: bool,
    #[serde(
        rename = "type",
        alias = "mailType",
        serialize_with = "ser_mail_type",
        deserialize_with = "de_mail_type"
    )]
    pub ty: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailTemplate {
    #[serde(rename = "type", alias = "mailType")]
    pub mail_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub survey_mail_id: String,
    #[serde(default)]
    pub platform: i64,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub expire_days: i64,
    /// 绝对过期时间戳（> 0 时优先于 expire_days；供种子/运营直接给出日期）。
    #[serde(default)]
    pub expire_at: i64,
    #[serde(default)]
    pub style: MailStyle,
    #[serde(default)]
    pub items: Vec<MailReward>,
    #[serde(default)]
    pub collection_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_extra: Option<MailArchiveItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailSeed {
    #[serde(default)]
    pub mails: Vec<MailTemplate>,
}

#[derive(Debug, Clone, Default)]
pub struct MailClaim {
    pub claims: Vec<(i64, i64)>,
    pub batch_rows: Vec<(String, i64, &'static str)>,
    pub items: Vec<MailReward>,
}

/// 寻访券的有效期属于券本身，不能用投递或邮件过期时间代替。
fn ticket_source(kind: &str) -> Option<(&'static str, Option<bool>)> {
    match kind {
        "LIMITED_TKT_GACHA_10" => Some(("LimitTenGachaItem", None)),
        "LINKAGE_TKT_GACHA" => Some(("LinkageGachaItem", Some(false))),
        "LINKAGE_TKT_GACHA_10" => Some(("LinkageGachaItem", Some(true))),
        "EXCLUSIVE_TKT_GACHA" => Some(("NormalGachaItem", Some(false))),
        "EXCLUSIVE_TKT_GACHA_10" => Some(("NormalGachaItem", Some(true))),
        _ => None,
    }
}

fn ticket_expiry(package: &dtnext_data::Package, id: &str, kind: &str) -> Option<i64> {
    let (source, ten) = ticket_source(kind)?;
    let row = package.record(GACHA_TABLE, source, id)?;
    if row.str("ItemId") != Some(id) {
        return None;
    }
    if let Some(ten) = ten {
        if row.bool("IsTen").unwrap_or(false) != ten {
            return None;
        }
        let pool = row.nonempty_str("GachaPoolId")?;
        package.record(GACHA_TABLE, "GachaPoolClient", pool)?;
    }
    row.i64("EndTime").filter(|expiry| *expiry > 0)
}

/// 元信息和发放共用静态判定。None 为普通附件，Err 为缺少发放依据的配置。
pub fn reward_kind(package: &dtnext_data::Package, id: &str) -> Option<String> {
    dtnext_rules_core::item::item_type_name(package, id)
        .or_else(|| {
            package
                .record("character_table", "Characters", id)
                .map(|_| "CHAR".to_owned())
        })
        .or_else(|| {
            [
                "CHAR_SKIN",
                "HOME_BACKGROUND",
                "NAME_CARD_SKIN",
                "PLAYER_AVATAR",
            ]
            .into_iter()
            .find(|kind| dtnext_rules_core::gallery::item_definition(package, kind, id).is_some())
            .map(str::to_owned)
        })
        .or_else(|| {
            let root = package.root_record(
                "building_data",
                dtnext_rules_core::tables::BUILDING_ROOT_CLASS,
            )?;
            root.table("CustomData")?
                .dict_record("Furnitures", id)
                .map(|_| "FURN".to_owned())
        })
}

pub fn attachment_expiry(
    package: &dtnext_data::Package,
    item: &MailReward,
) -> RuleResult<Option<i64>> {
    let (id, kind, count) = (item.id.as_str(), item.ty.as_str(), item.count);
    RuleError::internal_if(
        id.trim().is_empty() || count <= 0 || matches!(kind, "" | "NONE"),
        "邮件附件无效",
    )?;
    let catalog_type = reward_kind(package, id);
    if ticket_source(kind).is_some() || catalog_type.as_deref().and_then(ticket_source).is_some() {
        RuleError::internal_if(
            catalog_type.as_deref() != Some(kind),
            "寻访票内容包类型不一致",
        )?;
        let expiry = ticket_expiry(package, id, kind).or_internal("邮件寻访票缺少原生有效期")?;
        RuleError::internal_if(
            item.expires_at.is_some_and(|value| value != expiry),
            "不可修改原生限时寻访票有效期",
        )?;
        return Ok(Some(expiry));
    }
    if kind == "AP_ITEM" {
        RuleError::internal_if(
            catalog_type.as_deref() != Some(kind)
                || history::historical_ap(id).is_none()
                || item.expires_at.is_some(),
            "历史理智道具缺少发放规则",
        )?;
        return Ok(None);
    }
    let immediate_pack = kind == "ITEM_PACK" && id == crate::halfidle::ELITE_PACK;
    if !immediate_pack
        && (dtnext_rules_core::item::is_consumable_type(kind)
            || catalog_type
                .as_deref()
                .is_some_and(dtnext_rules_core::item::is_consumable_type))
    {
        RuleError::internal_if(
            catalog_type.as_deref() != Some(kind),
            "邮件附件与内容包不一致",
        )?;
        let permanent_ap = kind == "AP_SUPPLY"
            && package
                .record(ITEM_TABLE, "ApSupplies", id)
                .is_some_and(|row| !row.bool("HasTs").unwrap_or(false));
        if permanent_ap {
            RuleError::internal_if(
                item.expires_at.is_some_and(|value| value != -1),
                "永久理智道具不能附加限时",
            )?;
            return Ok(Some(-1));
        }
        let deadline = item
            .expires_at
            .filter(|n| *n > 0)
            .or_internal("邮件消耗品需明确独立的附件有效期限")?;
        return Ok(Some(deadline));
    }
    RuleError::internal_if(item.expires_at.is_some(), "普通邮件附件不应携带有效期限")?;
    Ok(None)
}
impl MailItem {
    /// 一封信只能整封发放；任一券先到期，则整封不再可领，原信及附件仍可查阅。
    pub fn claim_deadline(
        &self,
        package: Option<&dtnext_data::Package>,
    ) -> RuleResult<Option<i64>> {
        let mut deadline = (self.expire_at > 0).then_some(self.expire_at);
        if let Some(package) = package {
            for item in &self.items {
                if let Some(end) = attachment_expiry(package, item)?.filter(|end| *end > 0) {
                    deadline = Some(deadline.map_or(end, |earlier| earlier.min(end)));
                }
            }
        }
        Ok(deadline)
    }
}

pub fn grant_claim_rewards(
    state: &mut dtnext_state::PlayerState,
    package: &dtnext_data::Package,
    now: i64,
    rewards: &[MailReward],
) -> RuleResult<dtnext_rules_core::reward::GrantOutcome> {
    use crate::grant::{GrantOutcome, grant_rewards_with_chars, merge_item, merge_items};
    use crate::{GrantedItem, RuleError};
    use dtnext_rules_core::item::consumable::{self, GrantSource};

    let mut out = GrantOutcome::default();
    for reward in rewards {
        if let Some(expiry) = attachment_expiry(package, reward)? {
            RuleError::reject_if(expiry > 0 && now >= expiry, "邮件内的寻访券已过期")?;
            consumable::grant(
                state,
                &reward.id,
                reward.count,
                expiry,
                GrantSource::Activity,
            )?;
            merge_item(
                &mut out.items,
                GrantedItem {
                    id: reward.id.clone(),
                    count: reward.count,
                    ty: reward.ty.clone(),
                },
            );
            out.reward_items.push(serde_json::json!({
                "id": reward.id, "count": reward.count, "type": reward.ty, "charGet": null,
            }));
        } else if reward.ty == "AP_ITEM" {
            let ap = history::historical_ap(&reward.id)
                .and_then(|value| value.checked_mul(reward.count))
                .or_internal("历史理智数量无效")?;
            dtnext_rules_core::item::grant_ap(state, Some(package), now, ap)?;
            let item = GrantedItem {
                id: reward.id.clone(),
                count: reward.count,
                ty: reward.ty.clone(),
            };
            out.reward_items
                .push(crate::grant::reward_item_without_char(&item));
            merge_item(&mut out.items, item);
        } else {
            let bundle = RewardBundle::new(&reward.id, reward.count, &reward.ty);
            let grant =
                grant_rewards_with_chars(state, package, now, std::slice::from_ref(&bundle))?;
            if reward.ty == "CHAR" && grant.reward_items.len() as i64 != reward.count {
                return Err(RuleError::internal("邮件干员附件未完整发放"));
            }
            merge_items(&mut out.items, grant.items);
            out.reward_items.extend(grant.reward_items);
        }
    }
    Ok(out)
}

/// 元信息与缓存复用区间来自同一批期限，业务时间回拨时也要重新判断。
pub fn meta_window(
    list: &[MailItem],
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> (Vec<MailMetaInfo>, i64, Option<i64>) {
    let mut from = i64::MIN;
    let mut until: Option<i64> = None;
    let mut meta = Vec::with_capacity(list.len());
    for mail in list {
        if mail.expired(now) {
            from = from.max(mail.expire_at);
            continue;
        }
        if mail.expire_at > 0 {
            until = Some(until.map_or(mail.expire_at, |end| end.min(mail.expire_at)));
        }
        let has_item = mail.has_attachment()
            && match mail.claim_deadline(package) {
                Err(_) => false,
                Ok(None) => true,
                Ok(Some(end)) if end <= now => {
                    from = from.max(end);
                    false
                }
                Ok(Some(end)) => {
                    until = Some(until.map_or(end, |next| next.min(end)));
                    true
                }
            };
        meta.push(MailMetaInfo {
            mail_id: mail.mail_id,
            survey_mail_id: if mail.is_survey() {
                mail.survey_id()
            } else {
                String::new()
            },
            state: mail.state,
            create_time: mail.create_at,
            has_item,
            ty: mail.ty.clone(),
        });
    }
    (meta, from, until)
}

pub fn mailbox(
    mut list: Vec<MailItem>,
    mail_ids: &[i64],
    sys_mail_ids: &[i64],
    survey_mail_ids: &[String],
    now: i64,
) -> Vec<MailItem> {
    list.retain(|mail| {
        !mail.expired(now) && matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids)
    });
    list
}

pub fn receive(
    list: &mut [MailItem],
    mail_id: i64,
    request_type: Option<&str>,
    now: i64,
) -> MailClaim {
    let Some(mail) = list.iter_mut().find(|mail| {
        !mail.is_survey() && mail.mail_id == mail_id && type_matches(&mail.ty, request_type)
    }) else {
        return MailClaim::default();
    };
    if mail.receive_at != -1 || mail.expired(now) {
        return MailClaim::default();
    }
    mail.receive_at = now;
    mail.state = 1;
    MailClaim {
        claims: vec![(mail.mail_id, now)],
        batch_rows: Vec::new(),
        items: mail.items.clone(),
    }
}

pub fn receive_all(
    list: &mut [MailItem],
    mail_ids: &[i64],
    sys_mail_ids: &[i64],
    survey_mail_ids: &[String],
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> MailClaim {
    let mut claim = MailClaim::default();
    for mail in list.iter_mut() {
        if mail.is_survey() || !matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids) {
            continue;
        }
        // 批领只跳过过期邮件；显式请求配置错误的附件仍由发放事务整批拒绝。
        let status = if mail.receive_at != -1 {
            "already"
        } else if mail.expired(now)
            || matches!(mail.claim_deadline(package), Ok(Some(end)) if now >= end)
        {
            "expired"
        } else {
            "credited"
        };
        claim
            .batch_rows
            .push((normalize_type(&mail.ty), mail.mail_id, status));
        if status != "credited" {
            continue;
        }
        mail.receive_at = now;
        mail.state = 1;
        claim.claims.push((mail.mail_id, now));
        claim.items.extend(mail.items.iter().cloned());
    }
    claim
}

pub fn remove_all_received(
    list: &mut Vec<MailItem>,
    mail_ids: &[i64],
    sys_mail_ids: &[i64],
    survey_mail_ids: &[String],
) -> usize {
    let before = list.len();
    list.retain(|mail| {
        if !matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids) {
            return true;
        }
        let received = mail.receive_at != -1 || mail.state == 1;
        !received || mail.has_attachment()
    });
    before - list.len()
}

pub fn normalize_type(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return TYPE_FROM_SYSTEM.to_string();
    }
    match trimmed {
        "0" => TYPE_FROM_PERSON.to_string(),
        "1" => TYPE_FROM_SYSTEM.to_string(),
        "2" => TYPE_SURVEY.to_string(),
        other => other.to_string(),
    }
}

/// 请求里的 type 可能是枚举名或序号（不同客户端版本序列化不同），两者都接受。
fn type_matches(stored: &str, requested: Option<&str>) -> bool {
    let requested = some_or!(requested, return true);
    stored == normalize_type(requested)
}

fn matches_filters(
    mail: &MailItem,
    mail_ids: &[i64],
    sys_mail_ids: &[i64],
    survey_mail_ids: &[String],
) -> bool {
    match normalize_type(&mail.ty).as_str() {
        TYPE_FROM_PERSON => mail_ids.contains(&mail.mail_id),
        TYPE_FROM_SYSTEM => sys_mail_ids.contains(&mail.mail_id),
        TYPE_SURVEY => survey_mail_ids.iter().any(|id| id == &mail.survey_id()),
        _ => false,
    }
}

pub fn load_seed_bytes(bytes: &[u8]) -> std::io::Result<Vec<MailTemplate>> {
    if let Ok(seed) = dtnext_json::from_slice::<MailSeed>(bytes) {
        return Ok(seed.mails);
    }
    dtnext_json::from_slice::<Vec<MailTemplate>>(bytes).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("parse mail seed: {err}"),
        )
    })
}
