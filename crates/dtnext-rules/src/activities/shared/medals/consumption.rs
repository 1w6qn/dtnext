//! 活动消费按商店记账。首开与复刻各自累计，跨期达成取较高值。

use dtnext_rules_core::activity::{act9d0, act13d5, act38side, act44side, act46side};
use dtnext_rules_core::medal::{
    activity_template_shop, counter_key, counter_value, param_num, Derived,
};
use crate::{act13side, act17side, act19side, act27side, act29side};
use std::collections::HashMap;
use super::{Editions, PlayerState};

pub(super) fn evaluate(
    editions: &Editions<'_>,
    baselines: &HashMap<&str, i64>,
    state: &mut PlayerState,
    param: &[String],
) -> Option<Derived> {
    let (pkg, now) = (editions.pkg, editions.now);
    let mut activity = param.first()?.as_str();
    let mut target = param_num(param, 2, 0);
    if activity == act17side::REISSUE {
        activity = act17side::score_shop_activity(pkg, now)?;
        if activity == act17side::ORIGINAL {
            target = 4_000;
        }
    }
    if activity.is_empty() || target <= 0
        || (act9d0::token(pkg, activity).is_some() && !act9d0::rewarding(pkg, activity, now))
    {
        return None;
    }

    // 这两组消费章只比较商店计数器，不叠加已存档的勋章进度。
    if act27side::is_activity(activity) {
        return Some(shop_pair(
            state, editions.volcano? == act27side::ORIGINAL, target,
            "ActivityCoinCost|shop_act27side", "ActivityCoinCost|shop_act27sre",
        ));
    }
    if matches!(activity, act13side::ORIGINAL | act13side::RERUN) {
        return Some(shop_pair(
            state, act13side::reward_period_id(pkg, now)? == act13side::ORIGINAL, target,
            "ActivityCoinCost|shop_act13side", "ActivityCoinCost|shop_act13sre",
        ));
    }

    let key = counter_key("ActivityCoinCost", param)?;
    let shop = activity_template_shop(pkg, activity)?;
    let base = baselines.get(key.as_str()).copied().unwrap_or(0);
    let mut spent = counter_value(state, &format!("ActivityCoinCost|{shop}"));
    // 玛莉娅·临光的两期共用历史基线，其余复刻须分别加上各自的基线。
    if activity == act13d5::RERUN {
        if let Some(shop) = activity_template_shop(pkg, act13d5::ORIGINAL) {
            spent = spent.max(counter_value(state, &format!("ActivityCoinCost|{shop}")));
        }
    }
    let mut progress = base.saturating_add(spent);
    let by_table = |id: &'static str| activity_template_shop(pkg, id).map(|shop| (id, shop));
    let original = match activity {
        act19side::RERUN => Some((act19side::ORIGINAL, "shop_act19side")),
        act29side::RERUN => Some((act29side::ORIGINAL, "shop_act29side")),
        act38side::RERUN => by_table(act38side::ORIGINAL),
        act44side::RERUN => by_table(act44side::ORIGINAL),
        act46side::RERUN => by_table(act46side::ORIGINAL),
        _ => None,
    };
    if let Some((id, shop)) = original {
        let original_key = format!("ActivityCoinCost|{id}");
        let original_base = baselines.get(original_key.as_str()).copied().unwrap_or(0);
        let original_spent = counter_value(state, &format!("ActivityCoinCost|{shop}"));
        progress = progress.max(original_base.saturating_add(original_spent));
    }
    Some(Derived::Progress { progress, target })
}

fn shop_pair(
    state: &mut PlayerState,
    is_original: bool,
    rerun_target: i64,
    original_key: &str,
    rerun_key: &str,
) -> Derived {
    let original = counter_value(state, original_key);
    let (progress, target) = if is_original {
        (original, 4_000)
    } else {
        (original.max(counter_value(state, rerun_key)), rerun_target)
    };
    Derived::Progress { progress, target }
}
