use dtnext_data::List;
use dtnext_rules_core::backflow::open_server::lookup;
use dtnext_rules_core::prelude::*;

pub(crate) fn cycle<T>(rows: &[T], start: i64, count: i64) -> (i64, impl Iterator<Item = (&T, i64)>) {
    let len = rows.len() as i64;
    let full = count / len;
    let tail = count % len;
    let next = (start + tail) % len;
    let quantities = (0..count.min(len)).map(move |offset| {
        let index = ((start + offset) % len) as usize;
        (&rows[index], full + i64::from(offset < tail))
    });
    (next, quantities)
}

pub(crate) fn collect_levels<T, I: IntoIterator<Item = T>, K: PartialEq<i64> + From<i64>>(
    levels: impl IntoIterator<Item = i64>,
    claimed: &mut Vec<K>,
    mut resolve: impl FnMut(i64) -> RuleResult<Option<I>>,
) -> RuleResult<Vec<T>> {
    let mut rewards = Vec::new();
    for level in levels {
        if claimed.iter().any(|id| id == &level) {
            continue;
        }
        if let Some(items) = resolve(level)? {
            rewards.extend(items);
            claimed.push(level.into());
        }
    }
    Ok(rewards)
}

#[derive(Clone, Copy)]
pub(crate) struct ClaimFlag {
    pub ready: i64,
    pub claimed: i64,
}

pub(crate) const HISTORY: ClaimFlag = ClaimFlag {
    ready: 1,
    claimed: 0,
};

impl ClaimFlag {
    pub fn check(self, current: Option<i64>, closed: &str) -> RuleResult<bool> {
        if current == Some(self.claimed) {
            return Ok(false);
        }
        RuleError::reject_if(current != Some(self.ready), closed)?;
        Ok(true)
    }

    pub fn take(self, slot: Option<&mut Value>, closed: &str) -> RuleResult<bool> {
        let slot = slot.or_bad_request(closed)?;
        if !self.check(slot.as_i64(), closed)? {
            return Ok(false);
        }
        *slot = Value::from(self.claimed);
        Ok(true)
    }
}

pub(crate) enum SlotSelection {
    One(Option<i64>),
    All,
}

pub(crate) struct SlotRule {
    pub table: &'static str,
    pub list: &'static str,
    pub order: &'static str,
    pub points_required: Option<&'static str>,
    pub read_flag: fn(&Value) -> i64,
    pub missing_row: &'static str,
    pub missing_reward: &'static str,
}

impl SlotRule {
    pub fn rows<'a>(&self, data: Record<'a>, id: &str) -> Option<List<'a>> {
        lookup(data, self.table, id)?.list(self.list)
    }

    pub fn collect(
        &self,
        package: &Package,
        rows: Option<List<'_>>,
        slots: &mut [Value],
        selection: SlotSelection,
        points: i64,
    ) -> RuleResult<Option<Vec<RewardBundle>>> {
        let indices = match selection {
            SlotSelection::All => 0..slots.len(),
            SlotSelection::One(index) => index
                .and_then(|i| usize::try_from(i).ok())
                .filter(|&i| i < slots.len())
                .map_or(0..0, |i| i..i + 1),
        };
        let mut rewards = None;
        for index in indices {
            let slot = &mut slots[index];
            if (self.read_flag)(slot) != HISTORY.ready {
                continue;
            }
            let row = rows
                .and_then(|rows| rows.find_by_i64(self.order, index as i64 + 1))
                .or_internal(self.missing_row)?;
            if let Some(required) = self.points_required {
                if points < row.require_i64(required)? {
                    continue;
                }
            }
            let items = row.list("RewardList").or_internal(self.missing_reward)?;
            rewards
                .get_or_insert_with(Vec::new)
                .extend(RewardBundle::from_list(package, items)?);
            *slot = Value::from(HISTORY.claimed);
        }
        Ok(rewards)
    }
}
