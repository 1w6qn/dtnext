use crate::RewardBundle;
use crate::battle::activity::{DropRound, Drops};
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

impl Drops {
    pub(crate) fn edition_currency<'a, 'b>(
        &mut self,
        stage: &'a str,
        prefix: &str,
        editions: [(&'static str, &'static str, &'static str); 2],
        active: impl FnOnce() -> Option<&'b str>,
    ) -> Option<(&'a str, &'static str, &'static str)> {
        let suffix = stage.strip_prefix(prefix)?;
        clear_currency(&mut self.first, &mut self.normal, |id| editions.iter().any(|&(_, _, coin)| coin == id));
        let edition = active()?;
        let (edition, _, coin) = editions.into_iter().find(|&(id, _, _)| edition == id)?;
        Some((suffix, edition, coin))
    }

    pub(in crate::activities) fn fixed_currency<'a>(
        &mut self, round: DropRound<'a>, prefix: &str, coin: &str,
        open: fn(&dtnext_data::Package, &str, i64) -> bool, first: fn(&str) -> Option<i64>,
    ) -> Option<(&'a str, i64)> {
        let stage = &round.stage.stage_id;
        let suffix = stage.strip_prefix(prefix)?;
        clear_currency(&mut self.first, &mut self.normal, |id| id == coin);
        open(round.package, stage, round.started_at).then_some(())?;
        Some((suffix, first(suffix)?))
    }
}

pub fn first_clear_8(suffix: &str) -> Option<i64> {
    Some(match suffix {
        "01" | "02" | "ex01" | "ex02" => 40,
        "03" | "04" | "05" | "ex03" | "ex04" | "ex05" | "ex06" => 60,
        "06" | "07" | "08" | "ex07" | "ex08" => 80,
        _ => return None,
    })
}

pub fn first_clear_10(suffix: &str) -> Option<i64> {
    Some(match suffix {
        "01" | "02" | "03" => 30,
        "04" | "05" | "ex01" | "ex02" => 40,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" => 60,
        "08" | "09" | "10" | "ex07" | "ex08" | "s03" | "s04" => 80,
        _ => return None,
    })
}

/// 关卡范围和最低评级由活动决定，只有恰好满星才发放全额。
pub fn ap_currency(coin: &str, ap_cost: i64, rank: i64) -> RewardBundle {
    let count = if rank == COMPLETE_STATE { ap_cost } else { ap_cost / 2 };
    RewardBundle::new(coin, count, "ACTIVITY_ITEM")
}

impl Drops {
    pub(crate) fn award_currency(
        &mut self,
        coin: &str,
        first_count: i64,
        normal_base: Option<i64>,
        rank: i64,
    ) -> Option<i64> {
        self.first.push(RewardBundle::new(coin, first_count, "ACTIVITY_ITEM"));
        let base = normal_base.filter(|_| rank >= 2)?;
        let count = if rank >= COMPLETE_STATE { base } else { base / 2 };
        self.normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
        Some(count)
    }
}
