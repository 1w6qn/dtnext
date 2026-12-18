//! 复刻家具按当前持有量拆分为家具和凭证，只生成奖励清单。

use super::{RewardBundle, ITEM_TYPE_ENUM};
use crate::RuleError;
use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;

pub fn has_furniture_conversion(package: &Package, activity_id: &str, item_id: &str) -> bool {
    furniture_conversion(package, activity_id, item_id).is_some()
}

pub fn replication_entries<'a>(package: &'a Package, edition: &str) -> Option<List<'a>> {
    package
        .record("replicate_table", "Replications", edition)?
        .list("ReplicateList")
}

pub fn matching_replication_items<'a: 'id, 'id>(
    entries: List<'a>,
    item_id: &'id str,
) -> impl Iterator<Item = (Record<'a>, Record<'a>)> + 'id {
    entries.records().filter_map(move |row| {
        let item = row.table("Item")?;
        (item.str("Id") == Some(item_id)).then_some((row, item))
    })
}

/// 孤星和玛莉娅·临光只校验凭证 ID 和数量，跳过不完整的行。
pub fn positive_replication_exchange(
    package: &Package,
    edition: &str,
    item_id: &str,
) -> Option<(i64, i64)> {
    matching_replication_items(replication_entries(package, edition)?, item_id).find_map(
        |(row, item)| {
            let currency = row.table("ReplicateTokenItem")?;
            if currency.str("Id") != Some("REP_COIN") {
                return None;
            }
            let limit = item.i64("Count").filter(|count| *count > 0)?;
            let value = currency.i64("Count").filter(|count| *count > 0)?;
            Some((limit, value))
        },
    )
}

fn furniture_conversion<'a>(
    package: &'a Package,
    activity_id: &str,
    item_id: &str,
) -> Option<(dtnext_data::Record<'a>, dtnext_data::Record<'a>)> {
    matching_replication_items(replication_entries(package, activity_id)?, item_id).next()
}

pub fn duplicate_count(count: i64, owned: i64, limit: i64) -> i64 {
    let available = limit.saturating_sub(owned).max(0);
    count.saturating_sub(available).max(0)
}

pub fn split_furniture(
    state: &mut PlayerState,
    reward: &RewardBundle,
    limit: i64,
    vouchers: impl FnOnce(i64) -> Result<i64, RuleError>,
) -> Result<Vec<RewardBundle>, RuleError> {
    let owned = state
        .get_i64(&["building", "furniture", &reward.id, "count"])
        .unwrap_or(0)
        .max(0);
    let duplicates = duplicate_count(reward.count, owned, limit);
    let furniture = reward.count - duplicates;
    let mut rewards = Vec::with_capacity(2);
    if furniture > 0 {
        rewards.push(RewardBundle::new(&reward.id, furniture, "FURN"));
    }
    // 未超限时不读取凭证配置，部分条目只有家具定义。
    if duplicates > 0 {
        rewards.push(RewardBundle::new("REP_COIN", vouchers(duplicates)?, "REP_COIN"));
    }
    Ok(rewards)
}

pub fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let (entry, item) = furniture_conversion(package, activity_id, &reward.id)
        .ok_or_else(|| RuleError::internal("缺少复刻家具转换定义"))?;
    let valid = 1..=i64::from(i32::MAX);
    let limit = item
        .i64("Count")
        .filter(|count| valid.contains(count))
        .ok_or_else(|| RuleError::internal("复刻家具数量上限无效"))?;
    split_furniture(state, reward, limit, |duplicates| {
        entry
            .table("ReplicateTokenItem")
            .filter(|token| {
                token.str("Id") == Some("REP_COIN")
                    && token
                        .i64("Type")
                        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
                        == Some("REP_COIN")
            })
            .and_then(|token| token.i64("Count"))
            .and_then(|count| count.checked_mul(duplicates))
            .filter(|count| valid.contains(count))
            .ok_or_else(|| RuleError::internal("复刻家具转换数量无效"))
    })
}
