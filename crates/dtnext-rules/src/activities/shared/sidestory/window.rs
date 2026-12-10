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

    pub(in crate::activities) fn contains(self, row: Record<'_>, now: i64) -> bool {
        let end = match self {
            Self::Play => "EndTime",
            Self::Claim => "RewardEndTime",
        };
        row_in_window(row, "StartTime", end, now)
    }
}

pub(in crate::activities) fn row_in_window(
    row: Record<'_>,
    start_field: &str,
    end_field: &str,
    now: i64,
) -> bool {
    matches!((row.i64(start_field), row.i64(end_field)),
        (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
}

pub(in crate::activities) struct ActivityWindow {
    start: i64,
    play_end: i64,
    claim_end: i64,
}

impl ActivityWindow {
    pub(in crate::activities) fn read(row: Record<'_>) -> Option<Self> {
        let start = row.i64("StartTime")?;
        let play_end = row.i64("EndTime")?;
        let claim_end = row.i64("RewardEndTime")?;
        (start > 0 && start <= play_end && play_end <= claim_end).then_some(Self {
            start,
            play_end,
            claim_end,
        })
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
    ActivityWindow::read(row).map(ActivityWindow::bounds)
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
        .find(|id| in_window(package, id, now, period))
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

pub(in crate::activities) fn in_window(
    package: &Package,
    id: &str,
    now: i64,
    period: ActivityPeriod,
) -> bool {
    package
        .record("activity_table", "BasicInfo", id)
        .is_some_and(|row| period.contains(row, now))
}
