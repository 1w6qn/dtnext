//! 邮件（mail）的纯状态机与持久化数据结构。
//!
//! 邮件不走玩家存档（Account/PlayerState）：官方邮件库是跨账号的系统数据，
//! 由运营侧写入（活动奖励、维护补偿），玩家只读取、领取、删除。
//! 持久化在分片状态库的 aux 表（key = `mail:<uid>`，行内容 = 该账号的邮件数组），
//! 本模块只做纯状态机与领取规则。
//!
//! 字段形状对齐客户端反射（Torappu.ListMailBoxResponse.MailItem）：
//! mailId/type/uid/items[{type,id,count}]/from/subject/content/createAt/expireAt/receiveAt/state/style/collectionId。
//! 线上枚举形状按参考实现与客户端字段标注：MailItem.type（MailFromInfo）与 MailStyle.route
//! （MailRoute）是整数序号（客户端这两个字段没有 StringEnumConverter），只有 MailReward /
//! MailGet 的 type（ItemType）是字符串枚举名。元信息时间用 createTime，邮件本体用 createAt。
//!
//! 领取语义（对齐参考实现 DoctorateTs modules/mail/mail-manager.ts）：
//! - 过期判定只对「有限正数且 <= now」的 expireAt 生效；0/负数视为永久；
//! - 已领取（receiveAt != -1）的邮件不再重复发奖；
//! - 三个 id 列表分别匹配个人、系统及问卷邮件，问卷不走普通领取接口；
//! - 删除只针对请求命中的已读/已领邮件，未领附件与未读空信均保留；
//! - 本模块返回内存中的领取计划，分片负责原子提交邮件标记、奖励和收藏。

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

/// 邮件样式（客户端 ListMailBoxResponse.MailStyle）。route 在内存里存枚举名，线上发序号
/// （NORMAL=0 / TO_MONTHLYSUB=1）。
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

/// MailFromInfo 的线上序号：客户端 MailItem.type / MailMetaInfo.type 没有
/// `StringEnumConverter`，Newtonsoft 按枚举序号序列化（参考实现同样发数字）。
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

    /// 保留真实问卷 id，仅为没有该字段的旧邮件提供数值字符串兼容。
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

    /// 是否在给定时刻已过期。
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

/// 种子文件形状：{"mails": [MailTemplate, ...]}。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailSeed {
    #[serde(default)]
    pub mails: Vec<MailTemplate>,
}

/// 全量邮件库（user[uid] = 该账号的邮箱）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailState {
    #[serde(default)]
    pub user: BTreeMap<String, Vec<MailItem>>,
}

/// 领取结果：本轮新标记的邮件 + 附件。
#[derive(Debug, Clone, Default)]
pub struct MailClaim {
    /// 新标记「已领」的邮件（供发放失败时回滚）。
    pub claims: Vec<(i64, i64)>,
    /// 待发放附件（按邮件顺序拼接，未合并）。
    pub items: Vec<MailReward>,
}

/// 邮件附件没有期限；联动单抽券的有效期与绑定池以当前内容包的表为准。
/// 分片传入领取事务中的候选玩家；任何错误都不会提交附件或邮件收据。
pub fn grant_claim_rewards(
    state: &mut dtnext_state::PlayerState,
    package: &dtnext_data::Package,
    now: i64,
    rewards: &[crate::grant::RewardBundle],
) -> Result<crate::grant::GrantOutcome, crate::RuleError> {
    use crate::economy::consumable::{self, GrantSource};
    use crate::grant::{grant_rewards_with_chars, merge_item, merge_items, GrantOutcome};
    use crate::{GrantedItem, RuleError};

    const SINGLE_LINKAGE_TYPE: &str = "LINKAGE_TKT_GACHA";
    let item_type = |id: &str| {
        let row = package.record("item_table", "Items", id)?;
        package.enum_name(crate::item::ITEM_TYPE_ENUM, row.i64("ItemType")?)
    };

    let mut out = GrantOutcome::default();
    for reward in rewards {
        let catalog_is_single = item_type(&reward.id) == Some(SINGLE_LINKAGE_TYPE);
        if catalog_is_single || reward.item_type == SINGLE_LINKAGE_TYPE {
            if !catalog_is_single
                || reward.item_type != SINGLE_LINKAGE_TYPE
                || i32::try_from(reward.count).map_or(true, |n| n <= 0)
            {
                return Err(RuleError::internal("邮件附件的联动单抽券定义无效"));
            }
            let expiry = package
                .record("gacha_table", "LinkageGachaItem", &reward.id)
                .filter(|ticket| {
                    ticket.str("ItemId") == Some(reward.id.as_str())
                        && !ticket.bool("IsTen").unwrap_or(false)
                })
                .and_then(|ticket| {
                    let pool = ticket.str("GachaPoolId").filter(|pool| !pool.is_empty())?;
                    package.record("gacha_table", "GachaPoolClient", pool)?;
                    ticket.i64("EndTime").filter(|expiry| *expiry > 0)
                })
                .ok_or_else(|| RuleError::internal("邮件附件的联动单抽券缺少有效的绑定池或期限"))?;
            if now >= expiry {
                return Err(RuleError::bad_request("邮件内的联动单抽券已过期"));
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
            merge_items(&mut out.items, grant.items);
            out.reward_items.extend(grant.reward_items);
        }
    }
    Ok(out)
}

impl MailState {
    /// 全局唯一邮件 id：扫描现有最大值 + 1，最小 1000000（与参考实现同口径）。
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
        list.iter()
            .map(|mail| MailMetaInfo {
                        mail_id: mail.mail_id,
                        survey_mail_id: if mail.is_survey() {
                            mail.survey_id()
                        } else {
                            String::new()
                        },
                        state: mail.state,
                        create_time: mail.create_at,
                        has_item: i64::from(mail.has_attachment() && !mail.expired(now)),
                        ty: mail.ty.clone(),
            })
            .collect()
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
            items: mail.items.clone(),
        }
    }

    /// 一键领取：按三个 id 列表过滤后批量标记。
    pub fn receive_all(
        &mut self,
        uid: &str,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
        now: i64,
    ) -> MailClaim {
        let Some(list) = self.user.get_mut(uid) else {
            return MailClaim::default();
        };
        let mut claim = MailClaim::default();
        for mail in list.iter_mut() {
            if mail.is_survey() || !matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids) {
                continue;
            }
            if mail.receive_at != -1 || mail.expired(now) {
                continue;
            }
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
