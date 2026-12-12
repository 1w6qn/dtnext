use dtnext_data::{Package, Record};

#[derive(Clone, Copy)]
pub(in crate::activities) enum ActivityPeriod {
    Play,
    Claim,
}

impl ActivityPeriod {
    pub(in crate::activities) fn from_rewards(rewards: bool) -> Self {
        if rewards { Self::Claim } else { Self::Play }
    }

    pub(in crate::activities) fn end(self, row: Record<'_>) -> Option<i64> {
        row.i64(match self {
            Self::Play => "EndTime",
            Self::Claim => "RewardEndTime",
        })
    }

    // 只读该阶段的截止时间，游玩查询不依赖领奖字段。
    fn range(self, row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
        Some(row.i64("StartTime")?..=self.end(row)?)
    }

    pub(in crate::activities) fn contains(self, row: Record<'_>, now: i64) -> bool {
        self.range(row).is_some_and(|range| range.contains(&now))
    }

    pub(in crate::activities) fn positive_range(self, row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
        self.range(row).filter(|range| *range.start() > 0)
    }

    pub(in crate::activities) fn contains_with_positive_start(self, row: Record<'_>, now: i64) -> bool {
        self.positive_range(row).is_some_and(|range| range.contains(&now))
    }

    pub(in crate::activities) fn is_open(self, package: &Package, id: &str, now: i64) -> bool {
        package.record("activity_table", "BasicInfo", id)
            .is_some_and(|row| self.contains(row, now))
    }

    pub(in crate::activities) fn is_open_with_positive_start(
        self,
        package: &Package,
        id: &str,
        now: i64,
    ) -> bool {
        package.record("activity_table", "BasicInfo", id)
            .is_some_and(|row| self.contains_with_positive_start(row, now))
    }
}

pub(in crate::activities) struct ActivityWindow {
    start: i64,
    play_end: i64,
    claim_end: i64,
}

impl ActivityWindow {
    pub(in crate::activities) fn from_fields(row: Record<'_>) -> Option<Self> {
        Some(Self {
            start: row.i64("StartTime")?,
            play_end: ActivityPeriod::Play.end(row)?,
            claim_end: ActivityPeriod::Claim.end(row)?,
        })
    }

    pub(in crate::activities) fn validated(row: Record<'_>) -> Option<Self> {
        Self::from_fields(row)
            .filter(|w| w.start > 0 && w.start <= w.play_end && w.play_end <= w.claim_end)
    }

    pub(in crate::activities) fn allows(&self, period: ActivityPeriod, now: i64) -> bool {
        let end = match period {
            ActivityPeriod::Play => self.play_end,
            ActivityPeriod::Claim => self.claim_end,
        };
        (self.start..=end).contains(&now)
    }

    pub(in crate::activities) fn bounds(self) -> (i64, i64, i64) {
        (self.start, self.play_end, self.claim_end)
    }
}

pub(in crate::activities) fn validated_times(row: Record<'_>) -> Option<(i64, i64, i64)> {
    ActivityWindow::validated(row).map(ActivityWindow::bounds)
}

pub(in crate::activities) fn edition_at<'a>(
    package: &Package,
    now: i64,
    rewards: bool,
    editions: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let period = ActivityPeriod::from_rewards(rewards);
    editions
        .into_iter()
        .find(|id| period.is_open_with_positive_start(package, id, now))
}

pub(in crate::activities) fn latest_edition_at<'a>(
    editions: impl IntoIterator<Item = (&'a str, ActivityWindow)>,
    period: ActivityPeriod,
    now: i64,
) -> Option<&'a str> {
    editions
        .into_iter()
        .filter(|(_, window)| window.allows(period, now))
        .map(|(id, window)| (window.start, id))
        .max()
        .map(|(_, id)| id)
}
