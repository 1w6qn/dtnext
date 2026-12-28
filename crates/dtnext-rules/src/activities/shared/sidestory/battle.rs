use dtnext_rules_core::prelude::{Package, Record, RewardBundle};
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
        if let Some((edition, coin)) = self.edition_currency(stage, prefix, editions, active) {
            self.authored_currency(round, edition, coin);
        }
    }

    pub(in crate::activities) fn edition_currency<'a>(
        &mut self,
        stage: &str,
        prefix: &str,
        editions: [(&'static str, &'static str, &'static str); 2],
        active: impl FnOnce() -> Option<&'a str>,
    ) -> Option<(&'static str, &'static str)> {
        stage.strip_prefix(prefix)?;
        clear_currency(&mut self.first, &mut self.normal, |id| editions.iter().any(|&(_, _, coin)| coin == id));
        let edition = active()?;
        let (edition, _, coin) = editions.into_iter().find(|&(id, _, _)| edition == id)?;
        Some((edition, coin))
    }

    pub(in crate::activities) fn authored_currency(&mut self, round: DropRound<'_>, edition: &str, id: &str) {
        self.append_currency(round, edition, |table, first| table.item(first, id, None));
    }

    pub(in crate::activities) fn append_currency(
        &mut self, round: DropRound<'_>, edition: &str,
        reward: impl Fn(&FixedDrops<'_>, bool) -> Option<RewardBundle>,
    ) {
        let table = FixedDrops::load(round.package, edition, &round.stage.stage_id, round.rank);
        for (first, rewards) in [(true, &mut self.first), (false, &mut self.normal)] {
            if first && round.rank != COMPLETE_STATE {
                continue;
            }
            if let Some(item) = reward(&table, first).filter(|item| item.count > 0) {
                rewards.push(item);
            }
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
            self.authored_currency(round, edition, coin);
        }
    }
}

/// 首开和复刻可共用关卡 ID。仅当原表无固定奖励时才查同一期次、同一评级的掉落目录。
pub(in crate::activities) struct FixedDrops<'a> {
    pub pkg: &'a Package,
    pub edition: &'a str,
    pub stage: &'a str,
    pub rank: i64,
    pub info: Option<Record<'a>>,
}

impl<'a> FixedDrops<'a> {
    pub fn load(pkg: &'a Package, edition: &'a str, stage: &'a str, rank: i64) -> Self {
        Self { pkg, edition, stage, rank, info: stage_rewards(pkg, stage) }
    }

    fn authored(&self, first: bool, id: &str) -> Option<RewardBundle> {
        if first {
            first_item(self.pkg, self.info?, id)
        } else {
            fixed_item(self.pkg, self.info?, self.rank, id)
        }
    }

    fn configured(&self, first: bool, id: &str) -> Option<i64> {
        crate::battle::drop_patterns::fixed(self.pkg, self.edition, self.stage, self.rank, first, id)
    }

    pub fn count(&self, first: bool, id: &str) -> Option<i64> {
        self.authored(first, id).map(|item| item.count).or_else(|| self.configured(first, id))
    }

    pub fn item(&self, first: bool, id: &str, fallback_type: Option<&str>) -> Option<RewardBundle> {
        self.authored(first, id).or_else(|| {
            let count = self.configured(first, id)?;
            let ty = fallback_type.map(str::to_owned).or_else(|| dtnext_rules_core::item::item_type_name(self.pkg, id))?;
            Some(RewardBundle::new(id, count, ty))
        })
    }
}

pub(in crate::activities) fn stage_rewards<'a>(pkg: &'a Package, stage: &str) -> Option<Record<'a>> {
    pkg.stage(stage)?.table("StageDropInfo")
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
