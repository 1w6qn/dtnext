use crate::prelude::*;

#[derive(Clone, Copy)]
pub enum ActivityPeriod {
    Play,
    Claim,
}

impl ActivityPeriod {
    pub fn from_rewards(rewards: bool) -> Self {
        if rewards {
            Self::Claim
        } else {
            Self::Play
        }
    }

    pub fn end(self, row: Record<'_>) -> Option<i64> {
        row.i64(match self {
            Self::Play => "EndTime",
            Self::Claim => "RewardEndTime",
        })
    }

    fn range(self, row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
        Some(row.i64("StartTime")?..=self.end(row)?)
    }

    pub fn contains(self, row: Record<'_>, now: i64) -> bool {
        self.range(row).is_some_and(|range| range.contains(&now))
    }

    pub fn positive_range(self, row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
        self.range(row).filter(|range| *range.start() > 0)
    }

    pub fn contains_with_positive_start(self, row: Record<'_>, now: i64) -> bool {
        self.positive_range(row)
            .is_some_and(|range| range.contains(&now))
    }

    pub fn is_open(self, package: &Package, id: &str, now: i64) -> bool {
        package
            .activity_info(id)
            .is_some_and(|row| self.contains(row, now))
    }

    pub fn is_open_with_positive_start(self, package: &Package, id: &str, now: i64) -> bool {
        package
            .activity_info(id)
            .is_some_and(|row| self.contains_with_positive_start(row, now))
    }
}

pub struct ActivityWindow {
    start: i64,
    play_end: i64,
    claim_end: i64,
}

impl ActivityWindow {
    pub fn from_fields(row: Record<'_>) -> Option<Self> {
        Some(Self {
            start: row.i64("StartTime")?,
            play_end: ActivityPeriod::Play.end(row)?,
            claim_end: ActivityPeriod::Claim.end(row)?,
        })
    }

    pub fn validated(row: Record<'_>) -> Option<Self> {
        Self::from_fields(row)
            .filter(|w| w.start > 0 && w.start <= w.play_end && w.play_end <= w.claim_end)
    }

    pub fn for_activity(package: &Package, id: &str, kind: &str) -> Option<Self> {
        Self::validated(super::tables::verified_basic(package, id, kind)?)
    }

    pub fn allows(&self, period: ActivityPeriod, now: i64) -> bool {
        let end = match period {
            ActivityPeriod::Play => self.play_end,
            ActivityPeriod::Claim => self.claim_end,
        };
        (self.start..=end).contains(&now)
    }

    pub fn bounds(self) -> (i64, i64, i64) {
        (self.start, self.play_end, self.claim_end)
    }
}

pub fn validated_play_times(row: Record<'_>) -> Option<(i64, i64)> {
    let range = ActivityPeriod::Play.positive_range(row)?;
    (!range.is_empty()).then(|| range.into_inner())
}

pub fn validated_times(row: Record<'_>) -> Option<(i64, i64, i64)> {
    ActivityWindow::validated(row).map(ActivityWindow::bounds)
}

pub fn edition_at<'a>(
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

pub fn latest_edition_at<'a>(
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

/// 只有读到非正边界才表示该侧不受限。
pub fn in_activity_window(record: Record<'_>, now: i64) -> bool {
    let Some((start, end)) = record.i64("StartTime").zip(record.i64("EndTime")) else { return false };
    (start <= 0 || now >= start) && (end <= 0 || now <= end)
}

pub fn event_open(pkg: &Package, activity: &str, now: i64) -> bool {
    pkg.activity_info(activity)
        .is_some_and(|record| in_activity_window(record, now))
}

/// 游玩结束后仍可能领奖，缺少奖励截止时间时保持关闭。
pub fn mission_reward_open(package: &Package, id: &str, now: i64) -> bool {
    package
        .activity_info(id)
        .and_then(|row| ActivityPeriod::Claim.range(row))
        .is_some_and(|range| *range.start() >= 0 && range.contains(&now))
}
