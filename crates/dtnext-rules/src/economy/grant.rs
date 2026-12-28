mod sources;
use sources::activity;
pub(crate) use sources::gallery;

mod standard;
pub(crate) use standard::unlock_name_card_skin;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::item::consumable;
use dtnext_rules_core::tables::ITEM_TABLE;
use crate::char_grant::{grant_char, CharGetOutcome, CharPotent};
use crate::gacha::TicketSource;

pub use dtnext_rules_core::reward::{
    merge_item, merge_items, GrantOutcome, RewardBundle, RewardDecodeError,
};

pub(super) const MAX_CHAR_GRANTS_PER_BUNDLE: i64 = 8;

// 奖励回执要求没有潜能变化时也保留 potent: null。
fn char_get_json(received: &CharGetOutcome) -> Value {
    json!({
        "charInstId": received.char_inst_id,
        "charId": received.char_id,
        "isNew": received.is_new,
        "itemGet": received.items,
        "potent": received.potent,
    })
}

pub(crate) fn reward_item_without_char(item: &RewardBundle) -> Value {
    json!({ "id": item.id, "count": item.count, "type": item.item_type, "charGet": null })
}

pub(crate) fn record_item(
    items: &mut Vec<RewardBundle>,
    details: &mut Vec<Value>,
    reward: RewardBundle,
) {
    details.push(reward_item_without_char(&reward));
    merge_item(items, reward);
}

/// 发货与 charGet 来自同一次干员获取，避免重复入队或合并丢失潜能/凭证明细。
#[track_caller]
pub fn grant_rewards_with_chars(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<GrantOutcome> {
    grant_rewards_with_char_granter(state, package, now, rewards, |state, pkg, now, id| {
        grant_char(state, pkg, now, id, "NORMAL")
    })
}

#[track_caller]
pub(crate) fn grant_rewards_with_char_granter(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
    mut grant_char: impl FnMut(
        &mut PlayerState,
        &Package,
        i64,
        &str,
    ) -> RuleResult<CharGetOutcome>,
) -> RuleResult<GrantOutcome> {
    let mut out = GrantOutcome::default();
    for reward in rewards {
        if reward.id.is_empty() || reward.count <= 0 {
            continue;
        }
        if reward.item_type == "CHAR" {
            let count = reward.count.min(MAX_CHAR_GRANTS_PER_BUNDLE);
            for _ in 0..count {
                let received = grant_char(state, package, now, &reward.id)?;
                out.reward_items.push(json!({
                    "type": reward.item_type, "id": reward.id, "count": 1,
                    "charGet": char_get_json(&received),
                }));
            }
            merge_item(&mut out.items, RewardBundle { count, ..reward.clone() });
        } else {
            let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?;
            for item in granted {
                record_item(&mut out.items, &mut out.reward_items, item);
            }
        }
    }
    Ok(out)
}

/// 活动文件夹首次授予干员，之后在领取时直接提升该干员的潜能。
#[track_caller]
pub(crate) fn grant_activity_potential(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Value> {
    let mapping = package
        .record(ITEM_TABLE, "ActivityPotentialCharacters", &reward.id)
        .or_internal("活动文件夹缺少干员映射")?;
    let char_id = mapping.str("CharId").or_internal("活动文件夹缺少干员")?;
    let owned_inst = state.character_key(char_id).map(|key| {
        key.parse::<i64>().ok().filter(|inst| *inst > 0)
            .or_internal("活动文件夹对应的干员实例编号无效")
    }).transpose()?;
    let (mut received, copies) = if let Some(inst) = owned_inst {
        let received = CharGetOutcome {
            char_inst_id: inst,
            char_id: char_id.to_owned(),
            is_new: false,
            items: Vec::new(),
            potent: None,
        };
        (received, reward.count)
    } else {
        RuleError::internal_if(char_id.is_empty(), "活动文件夹发放后缺少干员实例")?;
        (grant_char(state, package, now, char_id, "NORMAL")?, reward.count - 1)
    };
    if copies > 0 {
        let inst = received.char_inst_id;
        let max = package
            .character(char_id)
            .and_then(|record| crate::char_ops::max_potential_rank(&record))
            .or_internal("内容包缺少该干员的潜能配置")?;
        let current = state.get_i64_or_zero(&["troop", "chars", &inst.to_string(), "potentialRank"]);
        let next = current.saturating_add(copies).min(max);
        if next > current {
            dtnext_rules_core::character::set_char_value(state, inst, "potentialRank", json!(next))?;
            dtnext_rules_core::mission::on_boost_potential(state, package, next)?;
            received.potent = Some(CharPotent { delta: next - current, now: next });
        }
    }
    state.record_rule("按活动文件夹授予干员或提升潜能");
    Ok(json!({
        "id": reward.id, "count": reward.count, "type": reward.item_type, "charGet": char_get_json(&received),
    }))
}

enum Receipt<'a> {
    Single,
    Batch(&'a mut Vec<RewardBundle>),
}

impl Receipt<'_> {
    fn add(&mut self, reward: &RewardBundle) {
        if let Self::Batch(items) = self {
            merge_item(items, reward.clone());
        }
    }
}

#[track_caller]
pub fn grant_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    grant_into(state, package, now, reward, Receipt::Single)
}

#[track_caller]
pub fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<RewardBundle>> {
    let mut items = Vec::new();
    for reward in rewards {
        grant_into(state, package, now, reward, Receipt::Batch(&mut items))?;
    }
    Ok(items)
}

// 回执按物品与类型合并，库存还可能有多个物品共用同一个余额字段。
pub(crate) fn checked_totals<'a>(
    state: &mut PlayerState,
    rewards: impl IntoIterator<Item = &'a RewardBundle>,
) -> Option<std::collections::BTreeMap<(&'a str, &'a str), i64>> {
    use dtnext_rules_core::item::{is_consumable_type, status_field};
    use std::collections::BTreeMap;
    let mut totals = BTreeMap::new();
    let mut balances = BTreeMap::new();
    for reward in rewards {
        let (id, ty) = (reward.id.as_str(), reward.item_type.as_str());
        let total = totals.entry((id, ty)).or_insert(0i64);
        *total = total.checked_add(reward.count)?;
        let path = if let Some(field) = status_field(ty) {
            vec!["status", field]
        } else if ty == "FURN" {
            vec!["building", "furniture", id, "count"]
        } else if is_consumable_type(ty) || matches!(ty, "CHAR" | "CHAR_SKIN" | "PLAYER_AVATAR" | "HOME_BACKGROUND" | "AP_GAMEPLAY") {
            continue;
        } else {
            vec!["inventory", id]
        };
        let balance = balances.entry(path).or_insert(0i64);
        *balance = balance.checked_add(reward.count)?;
    }
    for (path, count) in balances {
        state.get_i64_or_zero(&path).checked_add(count)?;
    }
    Some(totals)
}

pub(crate) fn grant_exact(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
    expiry: Option<i64>,
) -> RuleResult {
    if let Some(expiry) = expiry {
        consumable::grant(state, &reward.id, &reward.item_type, reward.count, expiry)?;
    } else {
        let expected = std::slice::from_ref(reward);
        let granted = grant_rewards(state, package, now, expected)?;
        RuleError::internal_if(granted.as_slice() != expected, "奖励未完整发放")?;
    }
    Ok(())
}

pub(crate) fn collection_rewards(package: &Package, pack: &RewardBundle) -> RuleResult<Vec<RewardBundle>> {
    let mut items = pack.unpack(package)?;
    for item in &mut items {
        item.count = item.count.min(9_999);
    }
    Ok(items)
}

#[track_caller]
fn grant_into(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
    mut receipt: Receipt<'_>,
) -> RuleResult<bool> {
    let id = reward.id.as_str();
    if id.is_empty() || reward.count <= 0 {
        return Ok(false);
    }
    if let Some(points) = activity::try_grant_points(state, package, now, reward, &receipt)? {
        let granted = !points.is_empty();
        if let Receipt::Batch(items) = receipt {
            merge_items(items, points);
        }
        return Ok(granted);
    }
    if reward.item_type == "UNI_COLLECTION" {
        let package = package.or_internal("收藏包发放需要内容包")?;
        let contents = collection_rewards(package, reward)?;
        // 普通收藏包按单条发放，回执只展开第一层，保留子项原有的数量和类型。
        let mut granted = false;
        for nested in &contents {
            if grant_reward(state, Some(package), now, nested)? {
                receipt.add(nested);
                granted = true;
            }
        }
        return Ok(granted);
    }

    let version = state.version();
    let granted = if let Some(granted) = activity::try_grant(state, package, now, reward)? {
        if granted && state.version() != version {
            state.record_rule("活动专属奖励入账");
            state.record_grant(id, &reward.item_type, reward.count);
        }
        granted
    } else if reward.item_type == "CHAR" {
        let Some(package) = package else {
            tracing::warn!(
                item = id,
                "reward granting: CHAR needs the content package; reward skipped"
            );
            return Ok(false);
        };
        for _ in 0..reward.count.min(MAX_CHAR_GRANTS_PER_BUNDLE) {
            let outcome = grant_char(state, package, now, id, "NORMAL")?;
            tracing::info!(
                char = id,
                char_inst_id = outcome.char_inst_id,
                is_new = outcome.is_new,
                "reward granting: char"
            );
        }
        true
    } else {
        standard::grant_item(state, package, now, reward)?
    };
    if granted {
        receipt.add(reward);
    }
    Ok(granted)
}

#[track_caller]
pub(crate) fn grant_confirmed_bundle(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Option<Vec<RewardBundle>>> {
    if reward.id.trim().is_empty() || reward.count <= 0 || reward.item_type == "NONE" {
        return Ok(None);
    }
    let expanded;
    let rewards: &[RewardBundle] = if reward.item_type == "UNI_COLLECTION" {
        let Some(package) = package else { return Ok(None) };
        let contents = collection_rewards(package, reward)?;
        if contents.iter().any(|entry| entry.item_type == "UNI_COLLECTION") {
            return Ok(None);
        }
        expanded = contents;
        &expanded
    } else {
        std::slice::from_ref(reward)
    };
    let mut draft = state.fork();
    let mut items = Vec::new();
    for reward in rewards {
        if !grant_into(&mut draft, package, now, reward, Receipt::Batch(&mut items))? {
            return Ok(None);
        }
    }
    draft.record_rule("整包奖励全部发放成功");
    *state = draft;
    Ok(Some(items))
}

#[track_caller]
pub(crate) fn grant_activity_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    rewards: &[RewardBundle],
    expiries: Option<&Value>,
) -> RuleResult<Vec<RewardBundle>> {
    let mut items = Vec::new();
    for reward in rewards {
        if !dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
            if !grant_into(state, Some(package), now, reward, Receipt::Batch(&mut items))? {
                return Err(RuleError::internal(format!(
                    "活动 {activity_id} 奖励未发放：{}",
                    reward.id
                )));
            }
            continue;
        }

        let expiry = expiries
            .and_then(|rows| rows.get(&reward.id))
            .and_then(Value::as_i64)
            .or_else(|| {
                if let Some(ticket) = TicketSource::for_kind(&reward.item_type) {
                    return ticket.expiry(package, &reward.id);
                }
                if reward.item_type == "AP_SUPPLY" {
                    let supply = package.ap_supply(&reward.id)?;
                    return (!supply.bool("HasTs")?).then_some(-1);
                }
                Some(-1)
            })
            .ok_or_else(|| {
                RuleError::internal(format!("活动 {activity_id} 奖励缺少有效期：{}", reward.id))
            })?;
        RuleError::reject_if(!consumable::active(expiry, now), "活动奖励中的限时道具已过期")?;
        consumable::grant(state, &reward.id, &reward.item_type, reward.count, expiry)?;
        merge_item(&mut items, reward.clone());
    }
    RuleError::internal_if(items.is_empty() && !rewards.is_empty(), "活动奖励未实际发放")?;
    Ok(items)
}
