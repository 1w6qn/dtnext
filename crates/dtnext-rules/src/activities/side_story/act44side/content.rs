use crate::activities::shared::content::{rows as tables, positive, pairs};
use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use crate::activities::shared::milestone::Milestone;
use crate::activities::shared::window::ActivityWindow;
use dtnext_rules_core::activity::act44side::{details, schedule};

const BEGINNER_CUSTOMER: &str = "citizen_beginner";

pub(super) struct Activity {
    pub window: ActivityWindow,
    pub entry_stage: String,
    pub token_id: String,
    pub token_cost: i64,
    pub patience_dialogue_round: i64,
    pub beginner_dialogue_round: i64,
    pub success_multiplier: i64,
    pub customers: Vec<String>,
    pub special_customers: Vec<String>,
    pub tags: Vec<String>,
    pub special_tag: String,
    pub choices: BTreeMap<String, Choice>,
    pub news: Vec<News>,
    pub customer_lines: Vec<String>,
    pub keeper_lines: Vec<String>,
    pub milestones: Vec<Milestone>,
}

pub(super) struct News {
    pub id: String,
    effect: Option<NewsEffect>,
}

#[derive(PartialEq, Eq)]
pub(super) enum NewsEffect {
    BothGains,
    Patience,
    InitialTrust,
    InitialAttention,
    TrustGain,
    AttentionGain,
    Favored(Vec<String>),
}

impl Activity {
    pub(super) fn news_effect(&self, id: &str) -> RuleResult<Option<&NewsEffect>> {
        if id.is_empty() {
            return Ok(None); // 试营业没有快讯。
        }
        self.news.iter().find(|row| row.id == id).and_then(|row| row.effect.as_ref())
            .map(Some).or_internal("无法识别当前相谈室快讯的效果")
    }
}

pub(super) struct Choice {
    pub trust: i64,
    pub attention: i64,
    pub patience: i64,
}

pub(super) fn load(package: &Package, id: &str) -> RuleResult<Activity> {
    let schedule =
        schedule(package, id).or_bad_request("未知的相谈室·御影活动")?;
    detail(package, id)
        .and_then(|row| read_activity(package, schedule, row))
        .ok_or_else(|| RuleError::bad_request(format!("相谈室·御影活动配置无效：{id}")))
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    schedule(package, id).is_some() && detail(package, id).is_some()
}

pub(super) fn token<'a>(package: &'a Package, id: &str) -> Option<(&'a str, String)> {
    let constants = detail(package, id)?.table("ConstData")?;
    let (id, item_type) = token_fields(package, constants)?;
    Some((id, item_type.to_owned()))
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    details(package).find_map(|(key, row)| (key == id).then_some(row))
}

fn read_activity(package: &Package, window: ActivityWindow, row: Record<'_>) -> Option<Activity> {
    let constants = row.table("ConstData")?;
    let (token_id, _) = token_fields(package, constants)?;
    let (mut customers, known_specials) = categories(row.list("CustomerDataMap")?)?;
    let (tags, special_tags) = categories(row.list("TagDataMap")?)?;
    let [special_tag] = special_tags.try_into().ok()?;
    let special_list = constants.list("SpecialCustomerListId")?;
    let special_customers: Vec<String> = (0..special_list.len())
        .map(|index| special_list.str(index).map(str::to_owned))
        .collect::<Option<_>>()?;
    let choices = pairs(row.list("ChoiceDataMap")?)
        .map(|entry| {
            let (key, value) = entry?;
            Some((
                key.to_owned(),
                Choice {
                    trust: value.i64_or_zero("TrustValue"),
                    attention: value.i64_or_zero("AttentionValue"),
                    patience: positive(value, "PatienceValue")?,
                },
            ))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    let mut milestones = tables(row.list("MileStoneList")?)
        .map(|milestone| {
            let milestone = milestone?;
            Some(Milestone {
                id: milestone.nonempty_str("MileStoneId")?.to_owned(),
                points: positive(milestone, "NeedPointCnt")?,
                reward: read_reward(package, milestone.table("RewardItem")?)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let customer_lines = keys(row.list("CustomerDialogMap")?)?;
    let keeper_lines = keys(row.list("KeeperDialogMap")?)?;
    if !customers.iter().any(|id| id == BEGINNER_CUSTOMER)
        || special_customers.is_empty()
        || special_customers
            .iter()
            .any(|id| !known_specials.contains(id))
        || tags.is_empty()
        || choices.len() < 2
        || customer_lines.is_empty()
        || keeper_lines.is_empty()
        || milestones.is_empty()
    {
        return None;
    }
    customers.retain(|id| id != BEGINNER_CUSTOMER);
    if customers.is_empty() {
        return None;
    }
    let mut groups: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for entry in pairs(row.list("CustomerDataMap")?) {
        let (id, customer) = entry?;
        if customers.iter().any(|member| member == id) {
            groups.entry(customer.nonempty_str("Name")?).or_default().push(id.to_owned());
        }
    }
    let news = pairs(row.list("NewsDataMap")?).map(|entry| {
        let (id, row) = entry?;
        (row.nonempty_str("Id")? == id).then(|| News {
            id: id.to_owned(),
            effect: row.str("Desc1").and_then(|text| news_rule(id, text, &groups)),
        })
    }).collect::<Option<Vec<_>>>()?;
    if news.is_empty() {
        return None;
    }
    milestones.sort_by(|a, b| (a.points, &a.id).cmp(&(b.points, &b.id)));

    Some(Activity {
        window,
        entry_stage: constants.nonempty_str("InformantUnlockStageId")?.to_owned(),
        token_id: token_id.to_owned(),
        token_cost: positive(constants, "InformantItemCount")?,
        patience_dialogue_round: positive(constants, "PatienceRCRoundNum")?,
        beginner_dialogue_round: positive(constants, "BeginnerPatienceRCRoundNum")?,
        success_multiplier: positive(constants, "ForCountBigSuccess")?,
        customers,
        special_customers,
        tags,
        special_tag,
        choices,
        news,
        customer_lines,
        keeper_lines,
        milestones,
    })
}

// Desc1 是玩法说明；Desc2 是新闻正文，常含与结算无关的百分比。
fn news_rule(id: &str, text: &str, groups: &BTreeMap<&str, Vec<String>>) -> Option<NewsEffect> {
    let body = text.trim().strip_prefix("本营业日内，")?.strip_suffix('。')?;
    let plain;
    let body = if let Some((prefix, color)) = body.split_once("<color=#") {
        let (rgb, tail) = color.split_once('>')?;
        let action = tail.strip_suffix("</color>")?;
        if !matches!(rgb.len(), 6 | 8) || !rgb.bytes().all(|ch| ch.is_ascii_hexdigit())
            || !matches!(action, "提升" | "增加") {
            return None;
        }
        plain = format!("{prefix}{action}");
        plain.as_str()
    } else {
        body
    };
    Some(match body {
        "客人兴味及信任均更易提升" => NewsEffect::BothGains,
        "客人进入焦躁状态所需的回合增加" => NewsEffect::Patience,
        "客人初始信任提升" => NewsEffect::InitialTrust,
        "客人初始兴味提升" => NewsEffect::InitialAttention,
        "客人的兴味更易提升" => NewsEffect::AttentionGain,
        "客人的信任值更易提升" => NewsEffect::TrustGain,
        _ => {
            let name = body.strip_suffix("客人出现概率提升")?;
            let members = if let Some(members) = groups.get(name) {
                members.clone()
            } else if (id, name) == ("news_10", "商人")
                && groups.get("体面人").is_some_and(|ids| ids.iter().any(|id| id == "businessmen")) {
                // 两期的快讯和客人表用词不一致，保留原版实测类别，不做模糊匹配。
                vec!["businessmen".to_owned()]
            } else {
                return None;
            };
            NewsEffect::Favored(members)
        }
    })
}

fn token_fields<'a>(package: &'a Package, constants: Record<'a>) -> Option<(&'a str, &'a str)> {
    Some((
        constants.nonempty_str("InformantItemId")?,
        package.enum_name(ITEM_TYPE_ENUM, constants.i64("InformantItemType")?)?,
    ))
}

fn read_reward(package: &Package, row: Record<'_>) -> Option<RewardBundle> {
    Some(RewardBundle::new(
        row.nonempty_str("Id")?,
        positive(row, "Count")?,
        package.enum_name(ITEM_TYPE_ENUM, row.i64_or_zero("Type"))?,
    ))
}

fn categories(list: List<'_>) -> Option<(Vec<String>, Vec<String>)> {
    let mut regular = Vec::new();
    let mut special = Vec::new();
    for entry in tables(list) {
        let entry = entry?;
        let value = entry.table("Value")?;
        let id = entry.nonempty_str("Key")?;
        if value.str("Id") != Some(id) {
            return None;
        }
        let category = if value.bool("IsSp").unwrap_or_default() {
            &mut special
        } else {
            &mut regular
        };
        category.push(id.to_owned());
    }
    Some((regular, special))
}

fn keys(list: List<'_>) -> Option<Vec<String>> {
    tables(list)
        .map(|entry| entry?.nonempty_str("Key").map(str::to_owned))
        .collect()
}
