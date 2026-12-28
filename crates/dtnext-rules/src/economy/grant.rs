mod sources;
use sources::activity;
pub(crate) use sources::gallery;

mod standard;
pub(crate) use standard::unlock_name_card_skin;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_rules_core::tables::ITEM_TABLE;
use crate::char_grant::{grant_char, CharGetOutcome, CharPotent};
use crate::gacha::TicketSource;
use standard::uni_collection_contents;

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

pub(crate) fn granted_item(reward: &RewardBundle) -> GrantedItem {
    GrantedItem {
        id: reward.id.clone(),
        count: reward.count,
        ty: reward.item_type.clone(),
    }
}

pub(crate) fn reward_item_without_char(item: &GrantedItem) -> Value {
    json!({ "id": item.id, "count": item.count, "type": item.ty, "charGet": null })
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
            merge_item(&mut out.items, GrantedItem { count, ..granted_item(reward) });
        } else {
            let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?;
            out.reward_items.extend(granted.iter().map(reward_item_without_char));
            merge_items(&mut out.items, granted);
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
    let owned_inst = state
        .object_keys(&["troop", "chars"])
        .unwrap_or_default()
        .iter()
        .find_map(|key| {
            if state.get_str(&["troop", "chars", key, "charId"]).as_deref() == Some(char_id) {
                key.parse::<i64>().ok().filter(|inst| *inst > 0)
            } else {
                None
            }
        });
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
            .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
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

#[track_caller]
pub fn grant_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    if let Some(granted) = activity::try_grant_points(state, package, now, reward, activity::Receipt::Single)? {
        return Ok(!granted.is_empty());
    }
    grant_item_or_bundle(state, package, now, reward)
}

#[track_caller]
fn grant_item_or_bundle(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    if reward.id.is_empty() || reward.count <= 0 {
        return Ok(false);
    }
    let version = state.version();
    if let Some(granted) = activity::try_grant(state, package, now, reward)? {
        if granted && state.version() != version {
            state.record_rule("活动专属奖励入账");
            state.record_grant(&reward.id, &reward.item_type, reward.count);
        }
        return Ok(granted);
    }
    let id = reward.id.as_str();
    if reward.item_type == "CHAR" {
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
        return Ok(true);
    }
    if reward.item_type != "UNI_COLLECTION" {
        return standard::grant_item(state, package, now, reward);
    }

    let Some(package) = package else {
        tracing::warn!(
            item = id,
            "reward granting: UNI_COLLECTION needs the content package; reward skipped"
        );
        return Ok(false);
    };
    let Some(contents) = uni_collection_contents(package, id, reward.count) else {
        tracing::warn!(
            item = id,
            "reward granting: UNI_COLLECTION has no UniCollectionInfo.UniqueItem config; reward skipped"
        );
        return Ok(false);
    };
    let mut granted = false;
    for nested in &contents {
        if grant_reward(state, Some(package), now, nested)? {
            granted = true;
        }
    }
    Ok(granted)
}

#[track_caller]
pub fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<GrantedItem>> {
    let mut out: Vec<GrantedItem> = Vec::new();
    for reward in rewards {
        if let Some(granted) = activity::try_grant_points(state, package, now, reward, activity::Receipt::Batch)? {
            merge_items(&mut out, granted);
            continue;
        }
        if reward.item_type == "UNI_COLLECTION" {
            let contents = package
                .and_then(|package| uni_collection_contents(package, &reward.id, reward.count));
            let Some(contents) = contents else {
                grant_reward(state, package, now, reward)?;
                continue;
            };
            for nested in &contents {
                if grant_reward(state, package, now, nested)? {
                    merge_item(&mut out, granted_item(nested));
                }
            }
        } else if grant_item_or_bundle(state, package, now, reward)? {
            merge_item(&mut out, granted_item(reward));
        }
    }
    Ok(out)
}

#[track_caller]
pub(crate) fn grant_confirmed_bundle(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Option<Vec<GrantedItem>>> {
    if reward.id.trim().is_empty() || reward.count <= 0 || reward.item_type == "NONE" {
        return Ok(None);
    }
    let expanded;
    let rewards: &[RewardBundle] = if reward.item_type == "UNI_COLLECTION" {
        let Some(package) = package else { return Ok(None) };
        let expected = package
            .record(ITEM_TABLE, "UniCollectionInfo", &reward.id)
            .and_then(|row| row.list("UniqueItem"))
            .map(|rows| rows.len());
        let Some(contents) = uni_collection_contents(package, &reward.id, reward.count)
            .filter(|rows| !rows.is_empty() && Some(rows.len()) == expected)
        else {
            return Ok(None);
        };
        if contents.iter().any(|entry| matches!(entry.item_type.as_str(), "NONE" | "UNI_COLLECTION")) {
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
        let granted = grant_rewards(&mut draft, package, now, std::slice::from_ref(reward))?;
        if granted.is_empty() {
            return Ok(None);
        }
        merge_items(&mut items, granted);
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
) -> RuleResult<Vec<GrantedItem>> {
    let mut items = Vec::new();
    for reward in rewards {
        if !dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
            let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?;
            if granted.is_empty() {
                return Err(RuleError::internal(format!(
                    "活动 {activity_id} 奖励未发放：{}",
                    reward.id
                )));
            }
            merge_items(&mut items, granted);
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
                    let supply = package.record(ITEM_TABLE, "ApSupplies", &reward.id)?;
                    return (!supply.bool("HasTs")?).then_some(-1);
                }
                Some(-1)
            })
            .ok_or_else(|| {
                RuleError::internal(format!("活动 {activity_id} 奖励缺少有效期：{}", reward.id))
            })?;
        RuleError::reject_if(expiry > 0 && now > expiry, "活动奖励中的限时道具已过期")?;
        consumable::grant(state, &reward.id, &reward.item_type, reward.count, expiry, GrantSource::Activity)?;
        merge_item(&mut items, granted_item(reward));
    }
    RuleError::internal_if(items.is_empty() && !rewards.is_empty(), "活动奖励未实际发放")?;
    Ok(items)
}
