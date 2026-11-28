//! Mission v2 的消耗品实例发放；旧 WAL 继续使用通用旧发奖管道。

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::grant::{merge_items, GrantOutcome, RewardBundle};
use crate::{GrantedItem, RuleError};

/// 按实际来源确定有效期，不能把活动赠送的同名理智药也套成周常期限。
fn consumable_expiry(
    pkg: &Package,
    now: i64,
    reward: &RewardBundle,
    source_type: &str,
) -> Result<i64, RuleError> {
    let weekly_ap = source_type == "WEEKLY"
        && reward.item_type == "AP_SUPPLY"
        && matches!(reward.id.as_str(), "ap_supply_lt_100" | "ap_supply_lt_120");
    let daily_agent = source_type == "DAILY"
        && reward.item_type == "EXTERMINATION_AGENT"
        && reward.id == "EXTERMINATION_AGENT";
    if weekly_ap || daily_agent {
        let item_type = pkg
            .record("item_table", "Items", &reward.id)
            .and_then(|item| item.i64("ItemType"))
            .and_then(|value| pkg.enum_name("enum__Torappu_ItemType", value));
        if item_type != Some(reward.item_type.as_str()) {
            return Err(RuleError::internal("任务消耗品类型与内容包不一致"));
        }
        if weekly_ap {
            let feature = pkg.record("item_table", "ApSupplies", &reward.id);
            if !feature.is_some_and(|feature| {
                feature.bool("HasTs") == Some(true) && feature.i64("Ap").unwrap_or(0) > 0
            }) {
                return Err(RuleError::internal("周常理智补给缺少有效限时物品定义"));
            }
        }
        // 周常补给、日常代理卡：领取后至下个自然周结束，即下下周一 04:00 前一秒。
        // 期限规则的证据及官服存档交叉核对见本轮审计报告，不从 HasTs 推断天数。
        // 与任务重置共用 UTC+8 周一 04:00 游戏周，而非领取时间简单加 14 天。
        // week_index 返回该周周一的游戏日序号，不是周序号。
        return super::week_index(now)
            .checked_add(14)
            .and_then(|day| day.checked_mul(86400))
            .and_then(|ts| ts.checked_sub(14401))
            .ok_or_else(|| RuleError::internal("任务消耗品有效期溢出"));
    }
    Err(RuleError::internal(format!(
        "任务消耗品缺少已核验的来源期限：{} ({source_type})",
        reward.id
    )))
}

/// 同物品同到期实例合并；新实例扫描全消耗品分配不重复的正 Int32 编号。
fn grant_consumable(
    state: &mut PlayerState,
    reward: &RewardBundle,
    expiry: i64,
) -> Result<(), RuleError> {
    if reward.count <= 0 || reward.count > i64::from(i32::MAX) {
        return Err(RuleError::internal("任务消耗品奖励数量无效"));
    }
    let item = reward.id.as_str();
    let mut existing: Option<(i32, String)> = None;
    let mut seen = BTreeSet::new();
    for key in state.object_keys(&["consumable", item]).unwrap_or_default() {
        let id = key
            .parse::<i32>()
            .map_err(|_| RuleError::internal("任务消耗品实例键不是有效 Int32"))?;
        if !seen.insert(id) {
            return Err(RuleError::internal("任务消耗品实例编号重复"));
        }
        if state.get_i64(&["consumable", item, &key, "ts"]) == Some(expiry)
            && existing
                .as_ref()
                .map(|(previous, _)| id < *previous)
                .unwrap_or(true)
        {
            existing = Some((id, key));
        }
    }
    let key = if let Some((_, key)) = existing {
        key
    } else {
        let mut maximum = match crate::ext::ext_get(state, &["mission", "consumableCursorV2"]) {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|id| *id >= 0 && *id <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("任务消耗品实例分配游标无效"))?,
        };
        for other in state.object_keys(&["consumable"]).unwrap_or_default() {
            for key in state
                .object_keys(&["consumable", &other])
                .unwrap_or_default()
            {
                let id = key
                    .parse::<i32>()
                    .map_err(|_| RuleError::internal("消耗品实例键不是有效 Int32"))?;
                maximum = maximum.max(i64::from(id));
            }
        }
        let id = maximum
            .checked_add(1)
            .filter(|id| *id <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("消耗品 Int32 实例编号已用尽"))?;
        crate::ext::ext_set_i64(state, &["mission", "consumableCursorV2"], id)?;
        let key = id.to_string();
        state.set_value(&["consumable", item, &key], json!({ "ts": expiry, "count": 0 }))?;
        key
    };
    let count = state
        .get_i64(&["consumable", item, &key, "count"])
        .ok_or_else(|| RuleError::internal("任务消耗品实例数量缺失或无效"))?;
    let next = count
        .checked_add(reward.count)
        .filter(|next| count >= 0 && *next <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("任务消耗品实例数量溢出或无效"))?;
    state.set_i64(&["consumable", item, &key, "count"], next)?;
    Ok(())
}

pub(super) fn grant_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    rewards: &[RewardBundle],
    source_type: &str,
) -> Result<GrantOutcome, RuleError> {
    let mut out = GrantOutcome::default();
    for reward in rewards {
        if reward.id.is_empty() || reward.count <= 0 {
            continue;
        }
        if crate::item::is_consumable_type(&reward.item_type) {
            if source_type == super::ACTIVITY_MISSION_TYPE
                && reward.id == crate::depot::ARKODC_SUPPLY_PACK
                && reward.item_type == "VOUCHER_MGACHA"
            {
                crate::grant::grant_consumable_instance(
                    state,
                    reward,
                    -1,
                    &["consumable", "instanceCursor"],
                )?;
            } else {
                let expiry = consumable_expiry(pkg, now, reward, source_type)?;
                grant_consumable(state, reward, expiry)?;
            }
            merge_items(
                &mut out.items,
                vec![GrantedItem {
                    id: reward.id.clone(),
                    count: reward.count,
                    ty: reward.item_type.clone(),
                }],
            );
            out.reward_items.push(json!({
                "id": reward.id, "count": reward.count, "type": reward.item_type,
                "charGet": serde_json::Value::Null,
            }));
        } else {
            let granted = crate::grant::grant_rewards_with_chars(
                state, pkg, now, std::slice::from_ref(reward),
            )?;
            merge_items(&mut out.items, granted.items);
            out.reward_items.extend(granted.reward_items);
        }
    }
    Ok(out)
}
