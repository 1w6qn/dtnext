use crate::RewardBundle;
use dtnext_rules_core::stage::COMPLETE_STATE;

pub fn favor_bonus(
    belongs: bool,
    active_at_start: impl FnOnce() -> bool,
    characters: &[&str],
    char_id: &str,
) -> bool {
    belongs && active_at_start() && characters.contains(&char_id)
}

pub fn stage_favor_bonus(
    characters: &[&str],
    char_id: &str,
    open_at_start: impl FnOnce() -> bool,
) -> bool {
    characters.contains(&char_id) && open_at_start()
}

/// 常驻或活动结束后也要移除展示表里的活动币，故在选取期次之前调用。
pub fn clear_currency(
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
    is_currency: impl Fn(&str) -> bool,
) {
    for rewards in [first, normal] {
        rewards.retain(|reward| !is_currency(&reward.id));
    }
}

pub fn edition_currency<'a>(
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
    editions: [(&str, &'static str); 2],
    active_at_start: impl FnOnce() -> Option<&'a str>,
) -> Option<&'static str> {
    clear_currency(first, normal, |id| editions.iter().any(|&(_, coin)| coin == id));
    let edition = active_at_start()?;
    editions.into_iter().find(|&(id, _)| edition == id).map(|(_, coin)| coin)
}

/// 关卡范围和最低评级由活动决定，只有恰好满星才发放全额。
pub fn ap_currency(coin: &str, ap_cost: i64, rank: i64) -> RewardBundle {
    let count = if rank == COMPLETE_STATE { ap_cost } else { ap_cost / 2 };
    RewardBundle::new(coin, count, "ACTIVITY_ITEM")
}

/// 返回普通掉落数量，供同量发放的额外代币使用。
pub fn award_currency(
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
    coin: &str,
    first_count: i64,
    normal_base: Option<i64>,
    rank: i64,
) -> Option<i64> {
    first.push(RewardBundle::new(coin, first_count, "ACTIVITY_ITEM"));
    let base = normal_base.filter(|_| rank >= 2)?;
    let count = if rank >= COMPLETE_STATE { base } else { base / 2 };
    normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    Some(count)
}
