//! 发奖入口。单项发放返回是否入账，批量发放还需按活动和收藏包规则生成响应明细。

mod activity;
pub(crate) mod gallery;
mod standard;

use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{GACHA_TABLE, ITEM_TABLE};
use dtnext_state::PlayerState;

use crate::{GrantedItem, RuleError};
use standard::uni_collection_contents;

pub use dtnext_rules_core::reward::{
    item_type_name, merge_item, merge_items, GrantOutcome, RewardBundle, RewardDecodeError,
};

/// 发货与 charGet 来自同一次干员获取，避免重复入队或合并丢失潜能/凭证明细。
pub fn grant_rewards_with_chars(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<GrantOutcome, RuleError> {
    grant_rewards_with_char_granter(state, package, now, rewards, |state, pkg, now, id| {
        crate::char_grant::grant_char(state, pkg, now, id, "NORMAL")
    })
}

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
    ) -> Result<crate::char_grant::CharGetOutcome, RuleError>,
) -> Result<GrantOutcome, RuleError> {
    use serde_json::{json, Value};

    let mut out = GrantOutcome::default();
    for reward in rewards {
        if reward.id.is_empty() || reward.count <= 0 {
            continue;
        }
        if reward.item_type == "CHAR" {
            for _ in 0..reward.count.clamp(0, 8) {
                let received = grant_char(state, package, now, &reward.id)?;
                let item_get: Vec<Value> = received
                    .items
                    .iter()
                    .map(|item| {
                        json!({
                            "type": item.ty, "id": item.id, "count": item.count,
                        })
                    })
                    .collect();
                let potent = received.potent.map(|potent| {
                    json!({
                        "delta": potent.delta, "now": potent.now,
                    })
                });
                out.reward_items.push(json!({
                    "type": reward.item_type, "id": reward.id, "count": 1,
                    "charGet": {
                        "charInstId": received.char_inst_id,
                        "charId": received.char_id,
                        "isNew": received.is_new,
                        "itemGet": item_get,
                        "potent": potent,
                    },
                }));
                merge_item(
                    &mut out.items,
                    GrantedItem {
                        id: reward.id.clone(),
                        count: 1,
                        ty: reward.item_type.clone(),
                    },
                );
            }
        } else {
            let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?;
            for item in &granted {
                out.reward_items.push(json!({
                    "type": item.ty, "id": item.id, "count": item.count, "charGet": Value::Null,
                }));
            }
            merge_items(&mut out.items, granted);
        }
    }
    Ok(out)
}

/// 活动文件夹首次授予干员，之后在领取时直接提升该干员的潜能。
pub(crate) fn grant_activity_potential(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<serde_json::Value, RuleError> {
    use serde_json::{json, Value};

    let mapping = package
        .record(ITEM_TABLE, "ActivityPotentialCharacters", &reward.id)
        .ok_or_else(|| RuleError::internal("活动文件夹缺少干员映射"))?;
    let char_id = mapping
        .str("CharId")
        .ok_or_else(|| RuleError::internal("活动文件夹缺少干员"))?;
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
    let (inst, mut char_get, copies) = if let Some(inst) = owned_inst {
        let get = json!({
            "charInstId": inst, "charId": char_id, "isNew": false, "itemGet": [], "potent": null,
        });
        (inst, get, reward.count)
    } else {
        let received = grant_rewards_with_chars(
            state,
            package,
            now,
            &[RewardBundle::new(char_id, 1, "CHAR")],
        )?;
        let get = received
            .reward_items
            .first()
            .and_then(|item| item.get("charGet"))
            .cloned()
            .unwrap_or(Value::Null);
        let inst = get["charInstId"]
            .as_i64()
            .ok_or_else(|| RuleError::internal("活动文件夹发放后缺少干员实例"))?;
        (inst, get, reward.count - 1)
    };
    if copies > 0 {
        let max = package
            .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
            .and_then(|record| record.i64("MaxPotentialLevel"))
            .unwrap_or(5);
        let current = state
            .get_i64(&["troop", "chars", &inst.to_string(), "potentialRank"])
            .unwrap_or(0);
        let next = current.saturating_add(copies).min(max);
        if next > current {
            dtnext_rules_core::character::set_char_value(state, inst, "potentialRank", json!(next))?;
            dtnext_rules_core::mission::on_boost_potential(state, package, next)?;
            char_get["potent"] = json!({"delta": next - current, "now": next});
        }
    }
    Ok(json!({
        "id": reward.id, "count": reward.count, "type": reward.item_type, "charGet": char_get,
    }))
}

/// 发放单个奖励；返回是否真的入账（缺少内容包的 CHAR 返回 false）。
pub fn grant_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id.is_empty() || reward.count <= 0 {
        return Ok(false);
    }
    if let Some(granted) = activity::try_grant(state, package, now, reward)? {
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
        // 数量通常是 1；上限截断避免畸形奖励数据把循环放大。
        for _ in 0..reward.count.clamp(1, 8) {
            let outcome = crate::char_grant::grant_char(state, package, now, id, "NORMAL")?;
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

/// 批量发放并聚合成响应 items（同 type+id 合并，保留首次出现顺序）。
pub fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut out: Vec<GrantedItem> = Vec::new();
    for reward in rewards {
        if let Some(granted) = activity::try_grant_batch(state, package, now, reward)? {
            merge_items(&mut out, granted);
            continue;
        }
        // 收藏包在响应里也按内容物展开（参考实现 `items:get` 收到的是 uniqueItem 列表）。
        if reward.item_type == "UNI_COLLECTION" {
            let contents = package
                .and_then(|package| uni_collection_contents(package, &reward.id, reward.count));
            let Some(contents) = contents else {
                grant_reward(state, package, now, reward)?;
                continue;
            };
            for nested in &contents {
                if grant_reward(state, package, now, nested)? {
                    merge_item(
                        &mut out,
                        GrantedItem {
                            id: nested.id.clone(),
                            count: nested.count,
                            ty: nested.item_type.clone(),
                        },
                    );
                }
            }
            continue;
        }
        if !grant_reward(state, package, now, reward)? {
            continue;
        }
        merge_item(
            &mut out,
            GrantedItem {
                id: reward.id.clone(),
                count: reward.count,
                ty: reward.item_type.clone(),
            },
        );
    }
    Ok(out)
}

/// 确认一项奖励完整发放后才发布候选状态；坏收藏包不能部分发放。
pub(crate) fn grant_confirmed_bundle(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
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
    *state = draft;
    Ok(Some(items))
}

pub(crate) fn grant_activity_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    rewards: &[RewardBundle],
    expiries: Option<&serde_json::Value>,
) -> Result<Vec<GrantedItem>, RuleError> {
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
            .and_then(serde_json::Value::as_i64)
            .or_else(|| match reward.item_type.as_str() {
                "LIMITED_TKT_GACHA_10" => package
                    .record(GACHA_TABLE, "LimitTenGachaItem", &reward.id)?
                    .i64("EndTime"),
                "LINKAGE_TKT_GACHA_10" => package
                    .record(GACHA_TABLE, "LinkageGachaItem", &reward.id)?
                    .i64("EndTime"),
                "AP_SUPPLY" => package
                    .record(ITEM_TABLE, "ApSupplies", &reward.id)
                    .filter(|row| !row.bool("HasTs").unwrap_or(false))
                    .map(|_| -1),
                _ => Some(-1),
            })
            .ok_or_else(|| {
                RuleError::internal(format!("活动 {activity_id} 奖励缺少有效期：{}", reward.id))
            })?;
        if expiry > 0 && now > expiry {
            return Err(RuleError::bad_request("活动奖励中的限时道具已过期"));
        }
        consumable::grant(state, &reward.id, reward.count, expiry, GrantSource::Activity)?;
        merge_item(
            &mut items,
            GrantedItem {
                id: reward.id.clone(),
                count: reward.count,
                ty: reward.item_type.clone(),
            },
        );
    }
    if items.is_empty() && !rewards.is_empty() {
        return Err(RuleError::internal("活动奖励未实际发放"));
    }
    Ok(items)
}

impl crate::rewards::RewardGrants for PlayerState {
    fn grant_reward(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<bool, RuleError> {
        grant_reward(self, Some(package), now, reward)
    }

    fn grant_rewards(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<Vec<GrantedItem>, RuleError> {
        grant_rewards(self, Some(package), now, rewards)
    }

    fn grant_rewards_with_chars(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<GrantOutcome, RuleError> {
        grant_rewards_with_chars(self, package, now, rewards)
    }
}
