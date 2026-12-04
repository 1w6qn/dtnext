//! 任务来源的消耗品有效期与奖励入账。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::economy::consumable::{self, GrantSource};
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
            let (expiry, source) = if source_type == super::ACTIVITY_MISSION_TYPE
                && reward.id == crate::depot::ARKODC_SUPPLY_PACK
                && reward.item_type == "VOUCHER_MGACHA"
            {
                (-1, GrantSource::Activity)
            } else {
                (consumable_expiry(pkg, now, reward, source_type)?, GrantSource::Mission)
            };
            consumable::grant(state, &reward.id, reward.count, expiry, source)?;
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
