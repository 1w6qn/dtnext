//! 邮件（mail）的纯状态机与持久化数据结构。
//!
//! 邮件不走玩家存档（Account/PlayerState）：官方邮件库是跨账号的系统数据，
//! 由运营侧写入（活动奖励、维护补偿），玩家只读取、领取、删除。因此与社交关系同构：
//! reactor 侧 MailStore 负责加载/落盘，本模块只做内存状态与领取规则。
//!
//! 字段形状对齐客户端反射（Torappu.ListMailBoxResponse.MailItem）：
//! mailId/type/uid/items[{type,id,count}]/from/subject/content/createAt/expireAt/receiveAt/state/style/collectionId。
//! 元信息（Torappu.MailMetaInfo）额外用 createTime 而不是 createAt——客户端这两个
//! 类分别取不同字段名，两边都输出以免界面显示时间缺失。
//!
//! 领取语义（对齐参考实现 DoctorateTs modules/mail/mail-manager.ts）：
//! - 过期判定只对「有限正数且 <= now」的 expireAt 生效；0/负数视为永久；
//! - 已领取（receiveAt != -1）的邮件不再重复发奖；
//! - 删除只针对请求命中的邮件，且「未领取但仍有附件」的邮件保留（否则附件永久丢失）；
//! - 领取分两阶段：先标记（receiveAt/state），reactor 拿到附件后调 shard 发放，
//!   发放失败时用 MailState::revert_claim 把标记复位，避免附件丢失。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 邮件类型（客户端 MailFromInfo 枚举）。
pub const TYPE_FROM_PERSON: &str = "FROM_PERSON";
pub const TYPE_FROM_SYSTEM: &str = "FROM_SYSTEM";
pub const TYPE_SURVEY: &str = "SURVEY";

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
        Self { ty: item_type.into(), id: id.into(), count }
    }
}

/// 邮件样式（客户端 ListMailBoxResponse.MailStyle）。route 是枚举名（NORMAL/TO_MONTHLYSUB）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailStyle {
    #[serde(default = "default_route")]
    pub route: String,
    #[serde(default)]
    pub banner: String,
}

fn default_route() -> String {
    "NORMAL".to_string()
}

impl Default for MailStyle {
    fn default() -> Self {
        Self { route: default_route(), banner: String::new() }
    }
}

/// 一封邮件。uid 为收件人；receive_at == -1 表示未领取（客户端同口径）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailItem {
    pub mail_id: i64,
    #[serde(rename = "type", alias = "mailType")]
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
}

fn unreceived() -> i64 {
    -1
}

impl MailItem {
    /// 是否仍有未领取的附件（决定「删除已读邮件」时能否删）。
    pub fn has_attachment(&self) -> bool {
        self.items.iter().any(|item| item.count > 0) && self.receive_at == -1
    }

    /// 是否在给定时刻已过期。
    pub fn expired(&self, now: i64) -> bool {
        self.expire_at > 0 && self.expire_at <= now
    }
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
    #[serde(default)]
    pub create_time: i64,
    #[serde(default)]
    pub has_item: i64,
    #[serde(rename = "type", alias = "mailType")]
    pub ty: String,
}

/// 邮件模板（种子文件里的一条；写入邮箱时补齐 mailId/uid/createAt/receiveAt）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailTemplate {
    #[serde(rename = "type", alias = "mailType")]
    pub mail_type: String,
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

    /// 首次访问某账号时按模板发种子邮件；已存在（哪怕空邮箱）则不重复发。
    pub fn ensure_user(&mut self, uid: &str, seed: &[MailTemplate], now: i64) -> bool {
        if self.user.contains_key(uid) {
            return false;
        }
        let mut list: Vec<MailItem> = Vec::new();
        for template in seed {
            let next_id = self
                .user
                .values()
                .flat_map(|l| l.iter())
                .map(|m| m.mail_id)
                .chain(list.iter().map(|mail| mail.mail_id))
                .max()
                .unwrap_or(0)
                .max(999_999)
                + 1;
            let expire_at = if template.expire_at > 0 {
                template.expire_at
            } else if template.expire_days > 0 {
                now + template.expire_days * 86_400
            } else {
                now + DEFAULT_EXPIRE_SECS
            };
            list.push(MailItem {
                mail_id: next_id,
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
            });
        }
        self.user.insert(uid.to_string(), list);
        true
    }

    /// 元信息列表（含已领取 / 已过期邮件，客户端靠 state/expireAt 自行过滤展示）。
    pub fn meta_list(&self, uid: &str) -> Vec<MailMetaInfo> {
        self.user
            .get(uid)
            .map(|list| {
                list.iter()
                    .map(|mail| MailMetaInfo {
                        mail_id: mail.mail_id,
                        survey_mail_id: String::new(),
                        state: mail.state,
                        create_time: mail.create_at,
                        has_item: i64::from(mail.has_attachment()),
                        ty: mail.ty.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 邮件列表：请求的三个 id 列表里命中任意一个即返回（三列表都为空 → 空列表）。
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
        let Some(mail) = list
            .iter_mut()
            .find(|mail| mail.mail_id == mail_id && type_matches(&mail.ty, request_type))
        else {
            return MailClaim::default();
        };
        if mail.receive_at != -1 || mail.expired(now) {
            return MailClaim::default();
        }
        mail.receive_at = now;
        mail.state = 1;
        MailClaim { claims: vec![(mail.mail_id, now)], items: mail.items.clone() }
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
            if !matches_filters(mail, mail_ids, sys_mail_ids, survey_mail_ids) {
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

    /// 回滚本次领取标记（发放失败时调用；只复位值未被后续改动过的邮件）。
    pub fn revert_claim(&mut self, uid: &str, claims: &[(i64, i64)]) -> usize {
        let Some(list) = self.user.get_mut(uid) else {
            return 0;
        };
        let mut reverted = 0;
        for (mail_id, receive_at) in claims {
            if let Some(mail) = list
                .iter_mut()
                .find(|mail| mail.mail_id == *mail_id && mail.receive_at == *receive_at)
            {
                mail.receive_at = -1;
                mail.state = 0;
                reverted += 1;
            }
        }
        reverted
    }

    /// 一键删除已读邮件；未领取且仍有附件的邮件保留（参考实现同口径）。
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
            mail.has_attachment()
        });
        before - list.len()
    }
}

fn normalize_type(raw: &str) -> String {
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
    mail_ids.contains(&mail.mail_id)
        || sys_mail_ids.contains(&mail.mail_id)
        || survey_mail_ids.iter().any(|id| id == &mail.mail_id.to_string())
}
