use dtnext_rules_core::prelude::*;

pub(super) const ORIGINAL: &str = "shop_act13side";
const RERUN: &str = "shop_act13sre";

pub(super) fn convert_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    shop_id: &str,
    original_shop: Option<&Value>,
    rewards: &mut Vec<RewardBundle>,
) -> RuleResult {
    if shop_id != RERUN {
        return Ok(());
    }
    let package = some_or!(package, return Ok(()));
    let entries = some_or!(super::replication_entries(package, "act13sre"), return Ok(()));
    let mut converted = Vec::new();
    for reward in rewards
        .iter_mut()
        .filter(|reward| reward.item_type == "FURN")
    {
        let (row, item) = some_or!(super::matching_replication_items(entries, &reward.id).next(), continue);
        let cap = item.i64_or_zero("Count");
        if cap <= 0 {
            continue;
        }
        let owned = state.get_i64_or_zero(&["building", "furniture", &reward.id, "count"]);
        let purchased = original_purchases(state, original_shop, &reward.id);
        let to_convert = dtnext_rules_core::reward::duplicate_count(reward.count, owned.max(purchased), cap);
        if to_convert == 0 {
            continue;
        }
        let replacement = row
            .table("ReplicateTokenItem")
            .and_then(|item| super::replication_voucher(package, item))
            .or_internal("长夜临光家具的情报凭证配置无效")?;
        let amount = replacement
            .count
            .checked_mul(to_convert).or_internal("长夜临光家具的情报凭证数量溢出")?;
        reward.count -= to_convert;
        converted.push(RewardBundle::new(
            replacement.id,
            amount,
            replacement.item_type,
        ));
    }
    rewards.retain(|reward| reward.count > 0);
    rewards.extend(converted);
    Ok(())
}

fn original_purchases(state: &mut PlayerState, shop: Option<&Value>, item_id: &str) -> i64 {
    let entry = some_or!(state.get(&[super::ROOT, ORIGINAL]), return 0);
    let entry = some_or!(entry.as_object(), return 0);
    shop.and_then(|shop| shop["shopGroup"].as_object())
        .into_iter()
        .flat_map(|groups| groups.values())
        .filter_map(|group| group["shopGood"].as_object())
        .flat_map(|goods| goods.iter())
        .filter(|(_, good)| good["item"]["id"].as_str() == Some(item_id))
        .fold(0i64, |sum, (id, good)| {
            let quantity = good["item"]["count"].i64_or_zero().max(0);
            sum.saturating_add(
                super::bought_count(entry, id)
                    .max(0)
                    .saturating_mul(quantity),
            )
        })
}
