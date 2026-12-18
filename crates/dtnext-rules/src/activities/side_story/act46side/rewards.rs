//! 活动结算的消耗品实例：只发内容包 RewardList 中的奖励，不从本地期限规则补造奖励。

use std::collections::{hash_map::Entry, HashMap};

use dtnext_data::Package;
use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_rules_core::reward::{ITEM_TYPE_ENUM, RewardBundle};
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Value};

use super::content::{Stage, ACTIVITY_TYPE};
use crate::activities::shared::rewards::ActivityRewards;
use crate::RuleError;

const RULES_FILE: &str = "activity-consumable-expiries";
const DEFAULT_RULES: &[u8] =
    include_bytes!("../../../../../../data/rule-data/activity-consumable-expiries.json");
const RANDOM_MATERIAL_VOUCHER: &str = "VOUCHER_MGACHA";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpiryBinding {
    activity_type: String,
    item_id: String,
    item_type: String,
    instance_expiry: InstanceExpiry,
    evidence: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum InstanceExpiry {
    Permanent,
    Fixed { unix_seconds: i64 },
}

impl InstanceExpiry {
    fn timestamp(&self) -> Option<i64> {
        match *self {
            Self::Permanent => Some(-1),
            Self::Fixed { unix_seconds } => (unix_seconds > 0).then_some(unix_seconds),
        }
    }
}

#[derive(Default)]
struct ActivityExpiries(HashMap<String, HashMap<String, ExpiryBinding>>);

impl ActivityExpiries {
    fn compile(package: &Package) -> Result<Self, String> {
        let bytes = package.rule_data(RULES_FILE).unwrap_or(DEFAULT_RULES);
        let entries: Vec<ExpiryBinding> =
            dtnext_json::from_slice(bytes).map_err(|error| error.to_string())?;
        // ItemTimeLimit 是 int 值字典，没有可按行解码的记录。只在编译规则时枚举，
        // 保留缺索引与空索引的区别，结算不分配键列表。
        let timed_items = package
            .keys(ITEM_TABLE, "ItemTimeLimit")
            .ok_or("物品期限索引未加载")?;
        let mut by_source = HashMap::<_, HashMap<_, _>>::new();
        for entry in entries {
            if entry.activity_type.is_empty()
                || entry.item_id.is_empty()
                || !dtnext_rules_core::item::is_consumable_type(&entry.item_type)
                || entry.instance_expiry.timestamp().is_none()
                || entry.evidence.is_empty()
                || entry.evidence.iter().any(|source| source.trim().is_empty())
            {
                return Err(format!("无效的活动消耗品期限条目：{}", entry.item_id));
            }
            // 版本移除规则不能作为实例的发放期限，也不能被旧来源配置覆盖。
            if timed_items.iter().any(|id| id == &entry.item_id) {
                return Err(format!(
                    "活动消耗品具有未核验的内容包期限：{}",
                    entry.item_id
                ));
            }
            match by_source
                .entry(entry.activity_type.clone())
                .or_default()
                .entry(entry.item_id.clone())
            {
                Entry::Vacant(slot) => {
                    slot.insert(entry);
                }
                Entry::Occupied(_) => {
                    return Err(format!("重复的活动消耗品期限条目：{}", entry.item_id));
                }
            }
        }
        Ok(Self(by_source))
    }

    fn expiry(&self, source: &str, reward: &RewardBundle) -> Option<i64> {
        let entry = self.0.get(source)?.get(&reward.id)?;
        (entry.item_type == reward.item_type)
            .then(|| entry.instance_expiry.timestamp())
            .flatten()
    }
}

fn instance_expiry(
    package: &Package,
    source: &str,
    reward: &RewardBundle,
    now: i64,
) -> Result<i64, RuleError> {
    let rules = package.cached_projection(|| match ActivityExpiries::compile(package) {
        Ok(rules) => rules,
        Err(error) => {
            tracing::warn!(%error, "忽略无效的活动消耗品期限配置");
            ActivityExpiries::default()
        }
    });
    let expiry = rules.expiry(source, reward).ok_or_else(|| {
        RuleError::internal(format!("活动结算道具缺少已核验的来源期限：{}", reward.id))
    })?;
    if expiry >= 0 && expiry <= now {
        return Err(RuleError::internal("活动结算道具期限已过"));
    }
    Ok(expiry)
}

pub(super) fn grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &Stage,
) -> Result<Vec<Value>, RuleError> {
    let mut items = Vec::new();
    for reward in &stage.rewards {
        let native_type = package
            .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
            .and_then(|item| item.i64("ItemType"))
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
        if reward.item_type == RANDOM_MATERIAL_VOUCHER
            || native_type == Some(RANDOM_MATERIAL_VOUCHER)
        {
            if native_type != Some(reward.item_type.as_str()) {
                return Err(RuleError::internal("活动结算道具类型与内容包不一致"));
            }
            let expiry = instance_expiry(package, ACTIVITY_TYPE, reward, now)?;
            consumable::grant(
                state,
                &reward.id,
                reward.count,
                expiry,
                GrantSource::Activity,
            )?;
            items.push(json!({
                "type": reward.item_type, "id": reward.id, "count": reward.count, "charGet": null,
            }));
        } else {
            let granted =
                state.grant_rewards_with_chars(package, now, std::slice::from_ref(reward))?;
            items.extend(granted.reward_items);
        }
    }
    Ok(items)
}
