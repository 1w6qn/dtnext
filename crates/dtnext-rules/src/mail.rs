//! 邮箱独立于 PlayerState，分片负责原子提交领取标记、附件和收藏。
//! MailReward 和 MailGet 的 type 用枚举名，邮件类型和路由用序号。
//! 客户端元信息的创建时间字段为 createTime，邮件本体为 createAt。

use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::tables::{GACHA_TABLE, ITEMS_CONTAINER, ITEM_TABLE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 邮件类型（客户端 MailFromInfo 枚举）。
pub const TYPE_FROM_PERSON: &str = "FROM_PERSON";
pub const TYPE_FROM_SYSTEM: &str = "FROM_SYSTEM";
pub const TYPE_SURVEY: &str = "SURVEY";
/// MailSenderData.SenderDict 中的罗德岛资源 ID，不是展示文案。
pub const RHODES_ISLAND_SENDER_ID: &str = "rhodes_island";

/// 缺省有效期（30 天），仅在模板声明 expireDays <= 0 时使用。
pub const DEFAULT_EXPIRE_SECS: i64 = 30 * 24 * 3600;

/// 邮件附件条目（客户端 MailReward / 领取响应 MailGet 同形）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailReward {
    #[serde(rename = "type", alias = "itemType")]
    pub ty: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub count: i64,
}

impl MailReward {
    pub fn new(id: impl Into<String>, count: i64, item_type: impl Into<String>) -> Self {
        Self {
            ty: item_type.into(),
            id: id.into(),
            count,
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
    if code == 1 {
        "TO_MONTHLYSUB"
    } else {
        "NORMAL"
    }
}

/// 线上枚举可能是序号也可能是名字（种子/旧档用名字），两种都必须能读。
#[derive(Deserialize)]
#[serde(untagged)]
enum WireEnum {
    Code(i64),
    Name(String),
}

fn ser_mail_type<S: serde::Serializer>(value: &String, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_i64(mail_type_ordinal(value))
}

fn de_mail_type<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(match WireEnum::deserialize(de)? {
        WireEnum::Code(code) => mail_type_name(code).to_string(),
        WireEnum::Name(name) => match name.trim().parse::<i64>() {
            Ok(code) => mail_type_name(code).to_string(),
            Err(_) => name,
        },
    })
}

fn ser_mail_route<S: serde::Serializer>(value: &String, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_i64(mail_route_ordinal(value))
}

fn de_mail_route<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(match WireEnum::deserialize(de)? {
        WireEnum::Code(code) => mail_route_name(code).to_string(),
        WireEnum::Name(name) => match name.trim().parse::<i64>() {
            Ok(code) => mail_route_name(code).to_string(),
            Err(_) => name,
        },
    })
}

/// 配置给指定收藏邮件的附加展示数据，对应原生 MailArchiveItemData。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailArchiveItem {
    pub id: String,
    #[serde(rename = "type")]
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
    /// 问卷使用独立字符串 id；旧数据缺键时读取端兼容数字 mailId。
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

    /// 是否仍有未领取的附件（决定「删除已读邮件」时能否删）。
    pub fn has_attachment(&self) -> bool {
        self.items.iter().any(|item| item.count > 0) && self.receive_at == -1
    }

    /// 非正的 expireAt 表示永久有效。
    pub fn expired(&self, now: i64) -> bool {
        self.expire_at > 0 && self.expire_at <= now
    }

    /// 按种子模板生成一封邮件；mailId 由调用方分配（分片侧用全局单调计数器）。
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
            archive_extra: template.archive_extra.as_ref()
                .filter(|entry| entry.matches(&template.collection_id))
                .cloned(),
        }
    }
}

/// 原生问卷邮件视图；没有普通邮件的 mailId/items/collectionId。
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

/// 邮件元信息（客户端 Torappu.MailMetaInfo）。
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
    pub has_item: i64,
    #[serde(
        rename = "type",
        alias = "mailType",
        serialize_with = "ser_mail_type",
        deserialize_with = "de_mail_type"
    )]
    pub ty: String,
}

/// 邮件模板（种子文件里的一条；写入邮箱时补齐 mailId/uid/createAt/receiveAt）。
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
    /// 有效天数（<= 0 时用 DEFAULT_EXPIRE_SECS）。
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailState {
    #[serde(default)]
    pub user: BTreeMap<String, Vec<MailItem>>,
}

#[derive(Debug, Clone, Default)]
pub struct MailClaim {
    /// 本次领取的 (mailId, receiveAt)。
    pub claims: Vec<(i64, i64)>,
    /// Type is part of the identity on legacy inboxes. Include only requested ordinary mail.
    pub batch_rows: Vec<(String, i64, &'static str)>,
    /// 待发放附件（按邮件顺序拼接，未合并）。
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
        let pool = row.str("GachaPoolId").filter(|pool| !pool.is_empty())?;
        package.record(GACHA_TABLE, "GachaPoolClient", pool)?;
    }
    row.i64("EndTime").filter(|expiry| *expiry > 0)
}

/// 元信息和发放共用静态判定。None 为普通附件，Err 为缺少发放依据的配置。
fn attachment_expiry(
    package: &dtnext_data::Package,
    id: &str,
    kind: &str,
    count: i64,
) -> Result<Option<i64>, crate::RuleError> {
    use crate::RuleError;
    if id.trim().is_empty() || count <= 0 || matches!(kind.trim(), "" | "NONE") {
        return Err(RuleError::internal("邮件附件的物品定义或数量无效"));
    }
    let catalog_type = package
        .record(ITEM_TABLE, ITEMS_CONTAINER, id)
        .and_then(|row| row.i64("ItemType"))
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
    if ticket_source(kind).is_some() || catalog_type.and_then(ticket_source).is_some() {
        if catalog_type != Some(kind) {
            return Err(RuleError::internal("邮件附件的寻访券类型与内容包不符"));
        }
        let expiry = ticket_expiry(package, id, kind)
            .ok_or_else(|| RuleError::internal("邮件附件的寻访券缺少有效配置或期限"))?;
        return Ok(Some(expiry));
    }
    // 邮件没有逐项期限，不能把信件有效期当作理智药时长。
    // 次生预案专用包在通用发奖中直接展开，不会写入消耗品实例。
    let immediate_pack = kind == "ITEM_PACK" && id == crate::halfidle::ELITE_PACK;
    if !immediate_pack
        && (dtnext_rules_core::item::is_consumable_type(kind)
            || catalog_type.is_some_and(dtnext_rules_core::item::is_consumable_type))
    {
        return Err(RuleError::internal("邮件消耗品缺少可核验的发放期限"));
    }
    Ok(None)
}

impl MailItem {
    /// 一封信只能整封发放；任一券先到期，则整封不再可领，原信及附件仍可查阅。
    pub fn claim_deadline(
        &self,
        package: Option<&dtnext_data::Package>,
    ) -> Result<Option<i64>, crate::RuleError> {
        let mut deadline = (self.expire_at > 0).then_some(self.expire_at);
        if let Some(package) = package {
            for item in &self.items {
                if let Some(end) = attachment_expiry(package, &item.id, &item.ty, item.count)? {
                    deadline = Some(deadline.map_or(end, |earlier| earlier.min(end)));
                }
            }
        }
        Ok(deadline)
    }
}

/// 分片传入领取事务中的候选玩家；任何错误都不会提交附件或邮件收据。
pub fn grant_claim_rewards(
    state: &mut dtnext_state::PlayerState,
    package: &dtnext_data::Package,
    now: i64,
    rewards: &[dtnext_rules_core::reward::RewardBundle],
) -> Result<dtnext_rules_core::reward::GrantOutcome, crate::RuleError> {
    use dtnext_rules_core::item::consumable::{self, GrantSource};
    use crate::grant::{grant_rewards_with_chars, merge_item, merge_items, GrantOutcome};
    use crate::{GrantedItem, RuleError};

    let mut out = GrantOutcome::default();
    for reward in rewards {
        if let Some(expiry) =
            attachment_expiry(package, &reward.id, &reward.item_type, reward.count)?
        {
            if now >= expiry {
                return Err(RuleError::bad_request("邮件内的寻访券已过期"));
            }
            consumable::grant(state, &reward.id, reward.count, expiry, GrantSource::Activity)?;
            merge_item(
                &mut out.items,
                GrantedItem {
                    id: reward.id.clone(),
                    count: reward.count,
                    ty: reward.item_type.clone(),
                },
            );
            out.reward_items.push(serde_json::json!({
                "id": reward.id, "count": reward.count, "type": reward.item_type, "charGet": null,
            }));
        } else {
            let grant =
                grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?;
            if reward.item_type == "CHAR" && grant.reward_items.len() as i64 != reward.count {
                return Err(RuleError::internal("邮件干员附件数量无法完整发放"));
            }
            merge_items(&mut out.items, grant.items);
            out.reward_items.extend(grant.reward_items);
        }
    }
    Ok(out)
}

impl MailState {
    /// 邮件 ID 在所有邮箱间共享。
    pub fn next_mail_id(&self) -> i64 {
        let max = self
            .user
            .values()
            .flat_map(|list| list.iter())
            .map(|mail| mail.mail_id)
            .max()
            .unwrap_or(0);
        (max + 1).max(1_000_000)
    }

    /// 保留历史元信息；原生元信息没有 expireAt，不把过期附件标为可领。
    pub fn meta_list(&self, uid: &str, now: i64) -> Vec<MailMetaInfo> {
        self.user.get(uid).map_or_else(Vec::new, |list| Self::meta_for(list, now))
    }

    pub fn meta_for(list: &[MailItem], now: i64) -> Vec<MailMetaInfo> {
        Self::meta_window(list, now, None).0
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
            let has_item = mail.has_attachment() && match mail.claim_deadline(package) {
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
                survey_mail_id: if mail.is_survey() { mail.survey_id() } else { String::new() },
                state: mail.state,
                create_time: mail.create_at,
                has_item: i64::from(has_item),
                ty: mail.ty.clone(),
            });
        }
        (meta, from, until)
    }

    /// 邮件列表：仅按该邮件类型对应的 id 列表匹配（三列表都为空 → 空列表）。
    pub fn mailbox(
        &self,
        uid: &str,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> Vec<MailItem> {
        self.user
            .get(uid)
            .map(|list| {
                list.iter()
                    .filter(|mail| matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 领取单封邮件：未命中 / 已过期 / 已领取 → 空领取结果。
    pub fn receive(
        &mut self,
        uid: &str,
        mail_id: i64,
        request_type: Option<&str>,
        now: i64,
    ) -> MailClaim {
        let Some(list) = self.user.get_mut(uid) else {
            return MailClaim::default();
        };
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

    /// 一键领取：按类别和 ID 过滤，跳过过期或已领取的邮件。
    pub fn receive_all(
        &mut self,
        uid: &str,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
        now: i64,
        package: Option<&dtnext_data::Package>,
    ) -> MailClaim {
        let Some(list) = self.user.get_mut(uid) else {
            return MailClaim::default();
        };
        let mut claim = MailClaim::default();
        for mail in list.iter_mut() {
            if mail.is_survey() || !matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids) {
                continue;
            }
            // 批领只跳过过期邮件；显式请求配置错误的附件仍由发放事务整批拒绝。
            let status = if mail.receive_at != -1 {
                "already"
            } else if mail.expired(now)
                || matches!(mail.claim_deadline(package), Ok(Some(end)) if now >= end) {
                "expired"
            } else {
                "credited"
            };
            claim.batch_rows.push((normalize_type(&mail.ty), mail.mail_id, status));
            if status != "credited" { continue; }
            mail.receive_at = now;
            mail.state = 1;
            claim.claims.push((mail.mail_id, now));
            claim.items.extend(mail.items.iter().cloned());
        }
        claim
    }

    /// 一键删除已读/已领邮件；保留未读空信及未领取附件。
    pub fn remove_all_received(
        &mut self,
        uid: &str,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> usize {
        let Some(list) = self.user.get_mut(uid) else {
            return 0;
        };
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
}

/// 种子/旧档里的 type 可能是序号或枚举名；写库前统一成枚举名。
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
    let Some(requested) = requested else {
        return true;
    };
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

/// 解析种子字节（`{"mails": [...]}` 或裸数组）；配置库/文件同一条解析路径。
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
