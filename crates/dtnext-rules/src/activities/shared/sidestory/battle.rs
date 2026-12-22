use dtnext_rules_core::prelude::{Package, Record, RewardBundle};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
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

    /// Called after the activity-specific edition filter. Never scale AP or
    /// copy a different edition's item when the selected stage lacks a quantity.
    pub(in crate::activities) fn authored_currency(&mut self, pkg: &Package, stage: &str, rank: i64, id: &str) {
        let Some(info) = stage_rewards(pkg, stage) else { return };
        if let Some(item) = first_item(pkg, info, id) { self.first.push(item); }
        if let Some(item) = fixed_item(pkg, info, rank, id) { self.normal.push(item); }
    }

    pub(in crate::activities) fn single_edition_currency(
        &mut self, round: DropRound<'_>, prefix: &str, coin: &str,
        open: fn(&Package, &str, i64) -> bool,
    ) {
        let stage = &round.stage.stage_id;
        if !stage.starts_with(prefix) { return; }
        clear_currency(&mut self.first, &mut self.normal, |id| id == coin);
        if open(round.package, stage, round.started_at) {
            self.authored_currency(round.package, stage, round.rank, coin);
        }
    }
}

pub(in crate::activities) fn stage_rewards<'a>(pkg: &'a Package, stage: &str) -> Option<Record<'a>> {
    pkg.record(STAGE_TABLE, STAGES_CONTAINER, stage)?.table("StageDropInfo")
}

pub(in crate::activities) fn first_item(pkg: &Package, info: Record<'_>, id: &str) -> Option<RewardBundle> {
    let mut item: Option<RewardBundle> = None;
    for field in ["FirstPassRewards", "FirstCompleteRewards"] {
        let Some(rows) = info.list(field) else { continue };
        for i in 0..rows.len() {
            let row = rows.table(i)?;
            if row.nonempty_str("Id")? != id { continue; }
            let next = RewardBundle::try_from_record(pkg, row, |key| key == id).ok()?;
            if let Some(current) = &mut item {
                if current.item_type != next.item_type { return None; }
                current.count = current.count.checked_add(next.count)?;
            } else {
                item = Some(next);
            }
        }
    }
    item
}

/// A weighted group can determine an exact quantity without guessing a drop
/// probability only if every possible outcome gives this item the same amount.
pub(in crate::activities) fn fixed_item(pkg: &Package, info: Record<'_>, rank: i64, id: &str) -> Option<RewardBundle> {
    let field = match rank { COMPLETE_STATE => "CompleteRewards", 2 => "PassRewards", _ => return None };
    let groups = info.list(field)?;
    let mut item: Option<RewardBundle> = None;
    for index in 0..groups.len() {
        let candidates = groups.table(index)?.list("Items")?;
        if candidates.is_empty() { return None; }
        let mut quantity = None;
        let mut matching = None;
        for i in 0..candidates.len() {
            let row = candidates.table(i)?;
            let key = row.nonempty_str("Id")?;
            if row.i64("Weight")? <= 0 { return None; }
            let count = if key == id {
                let bundle = RewardBundle::try_from_record(pkg, row, |key| key == id).ok()?;
                if matching.as_ref().is_some_and(|old: &RewardBundle| old.item_type != bundle.item_type) { return None; }
                let count = bundle.count;
                matching = Some(bundle);
                count
            } else { 0 };
            if quantity.is_some_and(|old| old != count) { return None; }
            quantity = Some(count);
        }
        if let Some(next) = matching {
            if let Some(old) = &mut item {
                if old.item_type != next.item_type { return None; }
                old.count = old.count.checked_add(next.count)?;
            } else { item = Some(next); }
        }
    }
    item
}
