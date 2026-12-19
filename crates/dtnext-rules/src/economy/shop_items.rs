//! 商店消耗品扣费、奖励内容与来源期限校验。

use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::reward::{merge_item, merge_items, ITEM_TYPE_ENUM, RewardBundle};
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use dtnext_state::PlayerState;

use dtnext_rules_core::item::consumable::{self, GrantSource};
use crate::{GrantedItem, RuleError};

const MAX_COUNT: i64 = i32::MAX as i64;

/// 先规划整笔扣费，足额才写；显式实例只支付该实例，不借用其它实例或 inventory。
pub(crate) fn charge_consumable(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    inst_id: Option<i64>,
    amount: i64,
) -> Result<bool, RuleError> {
    if amount < 0 || item_id.is_empty() {
        return Err(RuleError::internal("商店消耗品扣费配置无效"));
    }
    if amount == 0 {
        return Ok(true);
    }
    let selected = match inst_id {
        Some(id) => match i32::try_from(id).ok().filter(|id| *id > 0) {
            Some(id) => Some(id),
            None => return Ok(false),
        },
        None => None,
    };
    let mut instances = consumable::shop_payment_instances(state, item_id)?;
    // 原生比较器按 ts 升序；同期限按实例数值升序是本服务确定性 tie-break。
    // IsValid 与 gacha v3 一致：count > 0 && (ts < 0 || ts > now)。
    instances.retain(|instance| {
        instance.count > 0
            && (instance.ts < 0 || instance.ts > now)
            && selected.map_or(true, |id| instance.id == id)
    });
    instances.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
    let mut remaining = amount;
    let mut plan = Vec::new();
    for instance in instances {
        let debit = remaining.min(instance.count);
        plan.push((instance.key, instance.count - debit));
        remaining -= debit;
        if remaining == 0 {
            break;
        }
    }
    if remaining != 0 {
        return Ok(false);
    }
    let mut next = state.fork();
    for (key, count) in plan {
        next.set_i64(&["consumable", item_id, &key, "count"], count)?;
    }
    *state = next;
    Ok(true)
}

/// 官服导入种子 databases/1.json 的 consumable 中，这些具体物品已有 ts=-1 实例。
/// 不能把其它同类型物品、名字带 perm 的新物品或缺少 ItemTimeLimit 的物品推断为永久。
pub(crate) fn verified_permanent_type(item_id: &str) -> Option<&'static str> {
    Some(match item_id {
        "voucher_skin_2" => "VOUCHER_SKIN_V2",
        "randomMaterial_1"
        | "randomMaterial_3"
        | "randomMaterial_4"
        | "randomMaterial_6"
        | "randomMaterial_7"
        | "randomMaterial_8"
        | "randomMaterial_9"
        | "randomMaterial_10"
        | "randomMaterial_5d5"
        | "randomMaterialRune_1"
        | "randomMaterialRune_2"
        | "randomMaterialRune_3"
        | "randomMaterialRune_4"
        | "randomMaterialRune_5"
        | "randomMaterialRune_6"
        | "randomMaterialRune_8"
        | "randomMaterialRune_9"
        | "randomMaterialRune_10"
        | "randomMaterialRune_11"
        | "randomMaterialRune_12"
        | "randomMaterial_rhine2"
        | "randomMaterial_siesta2"
        | "randomMaterial_leith2"
        | "randomMaterial_act38side"
        | "randomMaterial_act46side" => "VOUCHER_MGACHA",
        "voucher_recruitR5_pick2"
        | "voucher_item_4pick1_1803"
        | "voucher_recruitR5_pick1803"
        | "voucher_recruitR5_pick2701"
        | "voucher_recruitR5_pick3801"
        | "voucher_recruitR5_pick5001"
        | "voucher_recruitR6_pick5301" => "VOUCHER_PICK",
        "renamingCard" => "RENAMING_CARD",
        "voucher_elite_II_4" => "VOUCHER_ELITE_II_4",
        "voucher_elite_II_5" => "VOUCHER_ELITE_II_5",
        "voucher_levelmax_5" => "VOUCHER_LEVELMAX_5",
        "voucher_skill_specialLevelMax_5" => "VOUCHER_SKILL_SPECIALLEVELMAX_5",
        "voucher_skill_specialLevelMax_6" => "VOUCHER_SKILL_SPECIALLEVELMAX_6",
        "advanced_material_voucher_perm" => "MATERIAL_ISSUE_VOUCHER",
        _ => return None,
    })
}

fn consumable_expiry(
    package: &Package,
    voucher: Option<&crate::VoucherTable>,
    reward: &RewardBundle,
) -> Result<i64, RuleError> {
    let item_type = package
        .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
        .and_then(|item| item.i64("ItemType"))
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
    if item_type != Some(reward.item_type.as_str()) {
        return Err(RuleError::internal("商店消耗品类型与内容包不一致"));
    }
    let timed_items = package
        .keys(ITEM_TABLE, "ItemTimeLimit")
        .ok_or_else(|| RuleError::internal("商店物品期限索引未加载"))?;
    let permanent = verified_permanent_type(&reward.id) == Some(reward.item_type.as_str())
        || (reward.item_type == "VOUCHER_PICK"
            && voucher.is_some_and(|table| table.permanent_char_pick(package, &reward.id)));
    if permanent && !timed_items.iter().any(|id| id == &reward.id) {
        return Ok(-1);
    }
    // AP_SUPPLY.HasTs 只说明限时，不能推出天数；任务周常期限也不能套用到商店来源。
    // 本入口没有已核验的限时商品发放期限，保守拒绝，禁止写 now 或随意使用商店结束时间。
    Err(RuleError::internal(format!(
        "商店消耗品缺少已核验的发放期限：{} ({})",
        reward.id, reward.item_type
    )))
}

struct PlannedReward {
    reward: RewardBundle,
    expiry: Option<i64>,
}

fn ordinary_reward_supported(item_type: &str) -> bool {
    dtnext_rules_core::item::status_field(item_type).is_some()
        || matches!(
            item_type,
            "MATERIAL"
                | "CARD_EXP"
                | "ACTIVITY_COIN"
                | "ACTIVITY_ITEM"
                | "PLOT_ITEM"
                | "TKT_GACHA_PRSV"
                | "EPGS_COIN"
                | "REP_COIN"
                | "VOUCHER_FULL_POTENTIAL"
                | "SO_CHAR_EXP"
                | "AP_GAMEPLAY"
                | "FURN"
                | "CHAR_SKIN"
                | "HOME_BACKGROUND"
                | "PLAYER_AVATAR"
                | "CHAR"
        )
}

/// 收藏包严格展开，不能复用通用管道里跳过缺失条目、夹断数量的宽松解码。
fn plan_reward(
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    reward: &RewardBundle,
    depth: usize,
    plan: &mut Vec<PlannedReward>,
) -> Result<(), RuleError> {
    if reward.id.is_empty() || !(1..=MAX_COUNT).contains(&reward.count) {
        return Err(RuleError::internal("商店奖励物品或数量配置无效"));
    }
    if reward.item_type == "UNI_COLLECTION" {
        if depth >= 8 {
            return Err(RuleError::internal("商店家具收藏包嵌套过深"));
        }
        let package = package.ok_or_else(|| RuleError::internal("商店家具收藏包需要内容包"))?;
        let contents = package
            .record(ITEM_TABLE, "UniCollectionInfo", &reward.id)
            .and_then(|record| record.list("UniqueItem"))
            .filter(|list| !list.is_empty())
            .ok_or_else(|| RuleError::internal("商店家具收藏包内容缺失或为空"))?;
        for index in 0..contents.len() {
            let nested = contents
                .table(index)
                .ok_or_else(|| RuleError::internal("商店家具收藏包条目无效"))?;
            let id = nested
                .str("Id")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| RuleError::internal("商店家具收藏包物品 ID 缺失"))?;
            let item_type = nested
                .i64("Type")
                .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
                .ok_or_else(|| RuleError::internal("商店家具收藏包奖励类型无效"))?;
            let count = nested
                .i64("Count")
                .filter(|count| *count > 0)
                .and_then(|count| count.checked_mul(reward.count))
                .filter(|count| *count <= MAX_COUNT)
                .ok_or_else(|| RuleError::internal("商店家具收藏包奖励数量无效或溢出"))?;
            plan_reward(
                Some(package),
                None,
                &RewardBundle::new(id, count, item_type),
                depth + 1,
                plan,
            )?;
        }
        return Ok(());
    }
    let expiry = if dtnext_rules_core::item::is_consumable_type(&reward.item_type)
        || reward.item_type == "LINKAGE_TKT_GACHA"
    {
        let package = package.ok_or_else(|| RuleError::internal("商店消耗品奖励需要内容包"))?;
        Some(consumable_expiry(package, voucher, reward)?)
    } else {
        if !ordinary_reward_supported(&reward.item_type) {
            return Err(RuleError::internal(format!(
                "商店奖励类型尚不支持：{}",
                reward.item_type
            )));
        }
        if reward.item_type == "CHAR" {
            let package = package.ok_or_else(|| RuleError::internal("商店干员奖励需要内容包"))?;
            if reward.count > 8
                || package
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, &reward.id)
                    .is_none()
            {
                return Err(RuleError::internal("商店干员奖励配置缺失或数量超限"));
            }
        }
        None
    };
    plan.push(PlannedReward {
        reward: reward.clone(),
        expiry,
    });
    Ok(())
}

/// 先核验全部奖励，再在隔离状态发货；任何条目不支持或发货失败都不能留下部分奖励。
pub(crate) fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    grant_rewards_with_voucher(state, package, None, now, rewards)
}

pub(super) fn grant_rewards_with_voucher(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut plan = Vec::new();
    for reward in rewards {
        plan_reward(package, voucher, reward, 0, &mut plan)?;
    }
    let mut totals = BTreeMap::<(&str, &str), i64>::new();
    for planned in &plan {
        let reward = &planned.reward;
        let total = totals
            .entry((reward.item_type.as_str(), reward.id.as_str()))
            .or_default();
        *total = total
            .checked_add(reward.count)
            .filter(|count| *count <= MAX_COUNT)
            .ok_or_else(|| RuleError::internal("商店合并奖励数量超出 Int32"))?;
    }
    let mut next = state.fork();
    let mut items = Vec::new();
    for planned in plan {
        let reward = planned.reward;
        if let Some(expiry) = planned.expiry {
            consumable::grant(&mut next, &reward.id, reward.count, expiry, GrantSource::Shop)?;
            merge_item(
                &mut items,
                GrantedItem {
                    id: reward.id,
                    count: reward.count,
                    ty: reward.item_type,
                },
            );
        } else {
            let granted = crate::grant::grant_rewards(
                &mut next,
                package,
                now,
                std::slice::from_ref(&reward),
            )?;
            if granted.len() != 1
                || granted[0].id != reward.id
                || granted[0].ty != reward.item_type
                || granted[0].count != reward.count
            {
                return Err(RuleError::internal("商店奖励未完整发放"));
            }
            merge_items(&mut items, granted);
        }
    }
    *state = next;
    Ok(items)
}
