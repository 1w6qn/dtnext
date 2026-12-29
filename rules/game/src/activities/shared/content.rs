use dtnext_data::{List, Package, Record};
use super::{tables, window};

#[derive(Clone, Copy)]
pub(in crate::activities) struct Schedule {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

impl Schedule {
    pub fn read(basic: Record<'_>) -> Option<Self> {
        let (start, end, reward_end) = window::validated_times(basic)?;
        Some(Self { start, end, reward_end })
    }

    pub fn verified(package: &Package, id: &str, kind: &str) -> Option<Self> {
        Self::read(tables::verified_basic(package, id, kind)?)
    }

    pub fn playing(self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
    }

    pub fn rewarding(self, now: i64) -> bool {
        (self.start..=self.reward_end).contains(&now)
    }

    pub fn accepts_result(self, started_at: i64, now: i64) -> bool {
        self.playing(started_at) && (started_at..=self.reward_end).contains(&now)
    }
}

// 与 List::records 不同，保留缺失的行，让调用者决定是否拒绝整张表。
pub(in crate::activities) fn rows(list: List<'_>) -> impl Iterator<Item = Option<Record<'_>>> {
    (0..list.len()).map(move |index| list.table(index))
}

pub(in crate::activities) fn pairs(
    list: List<'_>,
) -> impl Iterator<Item = Option<(&str, Record<'_>)>> {
    rows(list).map(|entry| {
        let entry = entry?;
        Some((entry.nonempty_str("Key")?, entry.table("Value")?))
    })
}

pub(in crate::activities) fn positive(row: Record<'_>, field: &str) -> Option<i64> {
    row.i64(field).filter(|&value| value > 0)
}

pub(in crate::activities) fn identifiers(list: List<'_>) -> Option<Vec<String>> {
    (0..list.len())
        .map(|index| list.str(index).filter(|id| !id.is_empty()).map(str::to_owned))
        .collect()
}
