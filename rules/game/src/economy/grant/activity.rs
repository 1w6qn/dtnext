use super::Receipt;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::story_collection;
use dtnext_rules_core::mission::collection;
use crate::activities::shared::side_story::SideStory;

#[track_caller]
pub(super) fn try_grant_points(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
    receipt: &Receipt<'_>,
) -> RuleResult<Option<Vec<RewardBundle>>> {
    let Some(package) = package.filter(|_| reward.item_type == "ACTIVITY_ITEM") else {
        return Ok(None);
    };
    // 自走棋测试期只有批量发放会走活动积分账本。
    let mut granted = match receipt {
        Receipt::Batch(_) => crate::autochess_verify1::progression::grant_points(state, package, now, reward)?,
        Receipt::Single => None,
    };
    if granted.is_none() {
        granted = crate::multiplay_verify2::grant_points(state, package, now, reward)?;
    }
    if granted.is_none() {
        granted = crate::multiplay_v3::grant_points(state, package, now, reward)?;
    }
    // 自动里程碑已经通过通用发放入口记账，积分以封顶后的实际数量为准。
    if let Some(item) = granted.as_ref().and_then(|items| items.iter().find(|i| i.id == reward.id)) {
        state.record_rule("活动积分入账");
        state.record_grant(&item.id, &item.item_type, item.count);
    }
    Ok(granted)
}

/// 活动明确拒绝发放时返回 Some(false)，不能继续写入背包。
pub(super) fn try_grant(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Option<bool>> {
    let id = reward.id.as_str();
    let ty = reward.item_type.as_str();
    if matches!(ty, "ACTIVITY_ITEM" | "ACT1VHALFIDLE_ITEM") && id.starts_with("act1vhalfidle_") {
        let package = some_or!(package, return Ok(Some(false)));
        return crate::halfidle::grant_activity_item(state, package, now, reward).map(Some);
    }
    if ty == "CHARM" {
        return crate::act12side::grant_charm(state, package, now, reward).map(Some);
    }
    let item = ty == "ACTIVITY_ITEM";
    let coin = ty == "ACTIVITY_COIN";
    if let Some(pkg) = package.filter(|_| item || ty == "FLOAT_PARADE") {
        if let Some(granted) = collection::grant_points(state, pkg, now, reward)? {
            return Ok(Some(granted));
        }
    }

    // 以下处理器的 false 仅表示未命中。重叠的货币规则按原顺序短路。
    let currency = item || coin;
    let granted = (currency || ty == "ET_STAGE")
        && crate::act3d0::grant_activity_item(state, package, now, reward)?
        || currency && crate::act11d0::grant_currency(state, reward)?
        || item && (
            story_collection::grant_currency(state, package, reward)?
            || crate::act12side::grant_activity_item(state, reward)?
            || crate::act13d5::grant_securities(state, reward)?
            || crate::act24side::grant_activity_item(state, package, now, reward)?
            || crate::act27side::event::grant_currency(state, reward)?
            || crate::act45side::grant_currency(state, reward)?
            || crate::act46side::currency::grant(state, reward)?
            || crate::act13side::grant_activity_item(state, reward)?
            || crate::act17side::grant_compass(state, reward)?
            || crate::act19side::grant_currency(state, reward)?
        )
        || (currency || ty == "ACT_CART_COMPONENT")
            && crate::act20side::grant_item(state, package, now, reward)?
        || item && (
            crate::act21side::economy::grant_currency(state, reward)?
            || crate::act25side::grant_currency(state, reward)?
            || crate::act29side::grant_activity_item(state, reward)?
            || crate::act32side::grant_currency(state, package, now, reward)?
            || crate::act36side::grant_recipe(state, reward)?
            || crate::act42side::economy::grant_currency(state, reward)?
            || crate::act35side::grant_currency(state, reward)?
            || crate::act38side::grant_currency(state, reward)?
            || crate::act44side::grant_currency(state, reward)?
            || SideStory::grant(state, reward)?
            || crate::arkhub::grant_currency(state, reward)?
            || crate::multiplayer::interlock::grant_points(state, package, now, reward)?
            || crate::activity_checkin::year5::grant_currency(state, reward)?
            || crate::mainss::grant_currency(state, package, reward)?
        );
    if granted {
        return Ok(Some(true));
    }
    if let Some(package) = package.filter(|_| currency) {
        if coin && crate::default_activity::grant_currency(state, package, now, reward)?
            || crate::act9d0::grant_currency(state, package, now, reward)?
        {
            return Ok(Some(true));
        }
    }
    Ok(None)
}
