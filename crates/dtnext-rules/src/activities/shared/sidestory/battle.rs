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

/// A stage prefix whose event coin has just one authored edition.
pub(crate) struct SingleEditionCurrency {
    pub prefix: &'static str,
    pub coin: &'static str,
    pub open: fn(&Package, &str, i64) -> bool,
}

impl SingleEditionCurrency {
    pub(crate) fn apply(&self, round: DropRound<'_>, drops: &mut Drops) {
        drops.single_edition_currency(round, self.prefix, self.coin, self.open);
    }
}

impl Drops {
    pub(in crate::activities) fn authored_edition_currency<'a>(
        &mut self,
        round: DropRound<'_>,
        prefix: &str,
        editions: [(&'static str, &'static str, &'static str); 2],
        active: impl FnOnce() -> Option<&'a str>,
    ) {
        let stage = &round.stage.stage_id;
        if let Some((_, edition, coin)) = self.edition_currency(stage, prefix, editions, active) {
            self.authored_currency(round.package, edition, stage, round.rank, coin);
        }
    }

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

    /// The caller supplies the active edition, which may share the original
    /// stage ID. Prefer authored quantities; a rank and episode must match
    /// exactly before supplementing them from the drop catalog.
    pub(in crate::activities) fn authored_currency(
        &mut self, pkg: &Package, edition: &str, stage: &str, rank: i64, id: &str,
    ) {
        let info = stage_rewards(pkg, stage);
        if rank == COMPLETE_STATE {
            if let Some(item) = info.and_then(|row| first_item(pkg, row, id))
                .or_else(|| configured_item(pkg, edition, stage, rank, true, id))
                .filter(|item| item.count > 0)
            {
                self.first.push(item);
            }
        }
        if let Some(item) = info.and_then(|row| fixed_item(pkg, row, rank, id))
            .or_else(|| configured_item(pkg, edition, stage, rank, false, id))
            .filter(|item| item.count > 0)
        {
            self.normal.push(item);
        }
    }

    pub(in crate::activities) fn single_edition_currency(
        &mut self, round: DropRound<'_>, prefix: &str, coin: &str,
        open: fn(&Package, &str, i64) -> bool,
    ) {
        let stage = &round.stage.stage_id;
        let Some(edition) = prefix.strip_suffix('_').filter(|_| stage.starts_with(prefix)) else { return };
        clear_currency(&mut self.first, &mut self.normal, |id| id == coin);
        if open(round.package, stage, round.started_at) {
            self.authored_currency(round.package, edition, stage, round.rank, coin);
        }
    }
}

pub(in crate::activities) fn configured_item(
    pkg: &Package, edition: &str, stage: &str, rank: i64, first: bool, id: &str,
) -> Option<RewardBundle> {
    let count = crate::battle::drop_patterns::fixed(pkg, edition, stage, rank, first, id)?;
    let ty = dtnext_rules_core::item::item_type_name(pkg, id)?;
    Some(RewardBundle::new(id, count, ty))
}

pub(in crate::activities) fn stage_rewards<'a>(pkg: &'a Package, stage: &str) -> Option<Record<'a>> {
    pkg.record(STAGE_TABLE, STAGES_CONTAINER, stage)?.table("StageDropInfo")
}

pub(in crate::activities) fn first_item(
    pkg: &Package,
    info: Record<'_>,
    id: &str,
) -> Option<RewardBundle> {
    // The common settlement grants FirstPassRewards on the first clear of
    // either rank; the activity hook only handles the first complete clear.
    let rows = info.list("FirstCompleteRewards")?;
    let mut reward = None;
    for i in 0..rows.len() {
        let row = rows.table(i)?;
        if row.nonempty_str("Id")? != id {
            continue;
        }
        let item = RewardBundle::try_from_record(pkg, row, |key| key == id).ok()?;
        accumulate(&mut reward, item)?;
    }
    reward
}

/// An authored group is fixed for an item only if every reachable choice
/// awards the same quantity. An explicit no-drop choice contributes zero.
pub(in crate::activities) fn fixed_item(
    pkg: &Package,
    info: Record<'_>,
    rank: i64,
    id: &str,
) -> Option<RewardBundle> {
    let field = match rank {
        COMPLETE_STATE => "CompleteRewards",
        2 => "PassRewards",
        _ => return None,
    };
    let mut reward = None;
    for group in info.record_lists(field)? {
        let mut quantity = None;
        let mut matching: Option<RewardBundle> = None;
        for row in group {
            match row.i64("Weight")? {
                0 => continue,
                ..0 => return None,
                _ => {}
            }
            let count = if row.nonempty_str("Id").is_none()
                && row.i64("Count")? == 0
                && row.enum_name("Type", dtnext_rules_core::reward::ITEM_TYPE_ENUM) == Some("NONE")
            {
                0
            } else {
                if !matches!(
                    row.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE)?,
                    "NORMAL" | "SPECIAL" | "ADDITIONAL" | "FUNITURE_DROP" | "CHARM_DROP"
                ) {
                    return None;
                }
                let item =
                    RewardBundle::try_from_record(pkg, row, |key| !key.is_empty()).ok()?;
                if item.id == id {
                    if matching.as_ref().is_some_and(|old| old.item_type != item.item_type) {
                        return None;
                    }
                    let count = item.count;
                    matching = Some(item);
                    count
                } else {
                    0
                }
            };
            if quantity.replace(count).is_some_and(|previous| previous != count) {
                return None;
            }
        }
        // No active choice is not a distribution.
        quantity?;
        if let Some(item) = matching {
            accumulate(&mut reward, item)?;
        }
    }
    reward
}

fn accumulate(target: &mut Option<RewardBundle>, item: RewardBundle) -> Option<()> {
    if let Some(old) = target {
        if old.item_type != item.item_type {
            return None;
        }
        old.count = old.count.checked_add(item.count)?;
    } else {
        *target = Some(item);
    }
    Some(())
}
