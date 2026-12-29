use dtnext_rules_core::item::consumable;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::{ITEM_TABLE, SHOP_CLIENT_TABLE};

const MAX_COUNT: i64 = i32::MAX as i64;

/// 先规划整笔扣费，足额才写；显式实例只支付该实例，不借用其它实例或 inventory。
pub(crate) fn charge_consumable(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    inst_id: Option<i64>,
    amount: i64,
) -> RuleResult<bool> {
    RuleError::internal_if(amount < 0 || item_id.is_empty(), "商店消耗品扣费配置无效")?;
    if amount == 0 {
        return Ok(true);
    }
    if inst_id.is_some_and(|id| id <= 0) {
        return Ok(false);
    }
    let Some(payment) = consumable::payment(state, now, item_id, inst_id, amount)? else {
        return Ok(false);
    };
    payment.apply(state)?;
    Ok(true)
}

/// 原生改名商品按其物品 ID 的期限发放实例，不以停售日作为到期日。
pub(in crate::economy) fn rename_valid_days(
    package: &Package,
    good_id: &str,
    item_id: &str,
) -> RuleResult<Option<i64>> {
    if package.release.is_none() {
        return Ok(None);
    }
    let native = package.record(SHOP_CLIENT_TABLE, "ShopGPDataDict", good_id);
    if !native.is_some_and(|row| {
        row.str("GoodId") == Some(good_id)
            && row
                .str("GiftPackageId")
                .is_some_and(|id| id.starts_with("Once_"))
    }) {
        return Ok(None);
    }
    let rows = package
        .root(ITEM_TABLE)
        .and_then(|table| table.list("ItemTimeLimit"))
        .or_internal("改名礼包物品期限表未加载")?;
    let mut dates = rows.records().filter(|row| row.str("Key") == Some(item_id));
    let days = dates
        .next()
        .and_then(|row| row.i64("Value"))
        .filter(|days| *days > 0 && dates.next().is_none())
        .or_internal("改名礼包缺少唯一且有效的物品期限")?;
    Ok(Some(days))
}

#[derive(Clone, Copy)]
struct PackClaim<'a> {
    good_id: &'a str,
    now: i64,
}

fn consumable_expiry(
    package: &Package,
    voucher: Option<&crate::VoucherTable>,
    reward: &RewardBundle,
    gift: Option<PackClaim<'_>>,
) -> RuleResult<i64> {
    let item_type = package
        .item(&reward.id)
        .and_then(|item| item.enum_name("ItemType", ITEM_TYPE_ENUM));
    RuleError::internal_if(
        item_type != Some(reward.item_type.as_str()),
        "商店消耗品类型与内容包不一致",
    )?;
    let time_limited = package
        .contains_key(ITEM_TABLE, "ItemTimeLimit", &reward.id)
        .or_internal("商店物品期限索引未加载")?;
    let permanent = package.release.is_some()
        && reward.item_type == "VOUCHER_PICK"
        && voucher.is_some_and(|table| table.permanent_char_pick(package, &reward.id));
    if !time_limited
        && (permanent
            || reward.item_type == "ITEM_PACK"
            || reward.item_type == "VOUCHER_SKIN_V2"
                && reward.id == crate::shop_buy::REVIEW_SKIN_VOUCHER)
    {
        return Ok(-1);
    }
    if let Some(claim) = gift {
        if reward.item_type == "VOUCHER_PICK" && !time_limited {
            let window = crate::depot::voucher_info(Some(package), voucher, &reward.id)
                .filter(|info| info.voucher_type == "CHAR_VOUCHER" && info.pick_num == 1)
                .and_then(|info| info.valid_time);
            if let Some((start, end)) = window {
                if start > 0 && start <= claim.now && claim.now < end {
                    return Ok(end);
                }
            }
        }
        if !time_limited
            && matches!(
                reward.item_type.as_str(),
                "VOUCHER_SKIN"
                    | "VOUCHER_ELITE_II_4"
                    | "VOUCHER_ELITE_II_5"
                    | "VOUCHER_ELITE_II_6"
                    | "VOUCHER_LEVELMAX_4"
                    | "VOUCHER_LEVELMAX_5"
                    | "VOUCHER_LEVELMAX_6"
                    | "VOUCHER_SKILL_SPECIALLEVELMAX_4"
                    | "VOUCHER_SKILL_SPECIALLEVELMAX_5"
                    | "VOUCHER_SKILL_SPECIALLEVELMAX_6"
            )
        {
            return Ok(-1);
        }
        if package.release.is_some()
            && crate::depot::supply_choice_unit(&reward.id, &reward.item_type).is_some()
            && crate::depot::voucher_info(Some(package), None, &reward.id).is_some()
        {
            let expiry = if reward.item_type == "MATERIAL_ISSUE_VOUCHER"
                && !reward.id.ends_with("_perm")
            {
                crate::shop::next_material_expiry(claim.now)
            } else {
                -1
            };
            return Ok(expiry);
        }
    }
    if reward.item_type == "RENAMING_CARD" && reward.count == 1 {
        if let Some(claim) = gift {
            if let Some(days) = rename_valid_days(package, claim.good_id, &reward.id)? {
                if let Some(expiry) = days
                    .checked_mul(86_400)
                    .and_then(|seconds| claim.now.checked_add(seconds))
                    .filter(|&expiry| claim.now > 0 && expiry > claim.now)
                {
                    return Ok(expiry);
                }
                return Err(RuleError::internal("改名礼包期限超出范围"));
            }
        }
    }
    // 不把其它来源的限时商品推断为永久或借用货架的停售时间。
    Err(RuleError::internal(format!(
        "商店消耗品缺少已核验的发放期限：{} ({})",
        reward.id, reward.item_type
    )))
}

struct PlannedReward {
    reward: RewardBundle,
    expiry: Option<i64>,
}

fn plan_reward(
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    reward: &RewardBundle,
    gift: Option<PackClaim<'_>>,
    depth: usize,
    plan: &mut Vec<PlannedReward>,
) -> RuleResult {
    RuleError::internal_if(
        reward.id.is_empty() || !(1..=MAX_COUNT).contains(&reward.count),
        "商店奖励物品或数量配置无效",
    )?;
    if reward.opens_on_grant(package)? {
        RuleError::internal_if(depth >= 8, "商店礼包嵌套过深")?;
        let package = package.or_internal("商店礼包需要内容包")?;
        for nested in reward.unpack(package)? {
            plan_reward(Some(package), None, &nested, None, depth + 1, plan)?;
        }
        return Ok(());
    }
    let expiry = if dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
        let package = package.or_internal("商店消耗品奖励需要内容包")?;
        Some(consumable_expiry(package, voucher, reward, gift)?)
    } else {
        if reward.item_type == "CHAR" {
            let package = package.or_internal("商店干员奖励需要内容包")?;
            RuleError::internal_if(
                reward.count > crate::grant::MAX_CHAR_GRANTS_PER_BUNDLE
                    || package.character(&reward.id).is_none(),
                "商店干员奖励配置缺失或数量超限",
            )?;
        } else if !dtnext_rules_core::item::is_direct_reward_type(&reward.item_type) {
            return Err(RuleError::internal(format!(
                "商店奖励类型尚不支持：{}",
                reward.item_type
            )));
        }
        None
    };
    plan.push(PlannedReward {
        reward: reward.clone(),
        expiry,
    });
    Ok(())
}

pub(crate) fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<RewardBundle>> {
    grant_rewards_with_voucher(state, package, None, now, rewards)
}

pub(in crate::economy) fn grant_rewards_with_voucher(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<RewardBundle>> {
    issue_rewards(state, package, voucher, now, rewards, None)
}

pub(in crate::economy) fn grant_gp_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    rewards: &[RewardBundle],
    good_id: &str,
) -> RuleResult<Vec<RewardBundle>> {
    issue_rewards(state, package, voucher, now, rewards, Some(PackClaim { good_id, now }))
}

fn issue_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    rewards: &[RewardBundle],
    gift: Option<PackClaim<'_>>,
) -> RuleResult<Vec<RewardBundle>> {
    let mut plan = Vec::new();
    for reward in rewards {
        plan_reward(package, voucher, reward, gift, 0, &mut plan)?;
    }
    crate::grant::checked_totals(state, plan.iter().map(|row| &row.reward))
        .filter(|totals| totals.values().all(|&count| count <= MAX_COUNT))
        .or_internal("商店合并奖励数量或库存溢出")?;
    state.try_update(|next| {
        let mut items = Vec::new();
        for planned in plan {
            crate::grant::grant_exact(next, package, now, &planned.reward, planned.expiry)?;
            merge_item(&mut items, planned.reward);
        }
        Ok(items)
    })
}
