//! 固定上线间隔与按本地星期安排上线。计划起终点不自动视为上线。

use super::*;

const HOUR: i64 = 3600;
const DAY: i128 = 24 * HOUR as i128;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum VisitSchedule {
    Interval(VisitInterval),
    Weekly(WeeklyVisits),
    Explicit(ExplicitVisits),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VisitInterval {
    pub interval_hours: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WeeklyVisits {
    pub weekdays: BTreeSet<Weekday>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<String>,
    pub utc_offset_minutes: i16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExplicitVisits {
    pub timestamps: Vec<i64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl WeeklyVisits {
    fn timepoints(&self) -> Result<BTreeSet<i128>> {
        ensure!(
            !self.weekdays.is_empty(),
            "visit_schedule.weekdays cannot be empty"
        );
        ensure!(
            (-720..=840).contains(&self.utc_offset_minutes),
            "visit_schedule.utc_offset_minutes must be between -720 and 840",
        );
        let parse = |unit: &str| {
            (unit.len() == 2 && unit.bytes().all(|b| b.is_ascii_digit()))
                .then(|| unit.parse::<u32>().ok())
                .flatten()
        };
        ensure!(
            self.time.is_some() == self.times.is_empty(),
            "visit_schedule needs exactly one of time or times"
        );
        ensure!(
            self.times.len() <= 8,
            "visit_schedule supports at most 8 times on a selected day"
        );
        let mut times = BTreeSet::new();
        for text in self.time.iter().chain(&self.times) {
            let second = text
                .split_once(':')
                .and_then(|(h, m)| {
                    let (h, m) = (parse(h)?, parse(m)?);
                    (h < 24 && m < 60).then_some(i128::from(h) * 3600 + i128::from(m) * 60)
                })
                .ok_or_else(|| {
                    anyhow::anyhow!("visit_schedule time {text:?} must be HH:MM (00:00 to 23:59)")
                })?;
            ensure!(
                times.insert(second),
                "duplicate visit_schedule time: {text}"
            );
        }
        Ok(times)
    }

    fn timestamps(&self, start: i64, finish: i64) -> Result<Vec<i64>> {
        let times = self.timepoints()?;
        let offset = i128::from(self.utc_offset_minutes) * 60;
        let (first, last) = (i128::from(start), i128::from(finish));
        let first_day = (first + offset).div_euclid(DAY);
        let last_day = (last + offset).div_euclid(DAY);
        Ok((first_day..=last_day)
            // 1970-01-01 是星期四；以星期一为 0。
            .filter(|d| {
                self.weekdays
                    .iter()
                    .any(|&w| (d + 3).rem_euclid(7) == w as i128)
            })
            .flat_map(|d| times.iter().map(move |&time| d * DAY + time - offset))
            .filter(|t| (first..=last).contains(t))
            .map(|t| t as i64)
            .collect())
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Shift {
    #[serde(rename = "from")]
    pub start: i64,
    #[serde(rename = "through")]
    pub end: i64,
    pub visit_at_start: bool,
    pub visit_at_end: bool,
}

impl Shift {
    pub fn can_plan(self) -> bool {
        // 最后一次上线之后只观察自然推进，不为了区间外的生产重新排班。
        self.visit_at_start && self.visit_at_end
    }
}

pub(super) fn validate(options: &Options) -> Result<()> {
    let Some(calendar) = options.visit_schedule.as_ref() else {
        return Ok(());
    };
    ensure!(
        options.shift_pattern.is_empty(),
        "visit_schedule cannot be combined with shift_pattern"
    );
    match calendar {
        VisitSchedule::Interval(interval) => ensure!(
            (1..=168).contains(&interval.interval_hours),
            "visit_schedule.interval_hours must be 1..=168"
        ),
        VisitSchedule::Weekly(weekly) => {
            weekly.timepoints()?;
        }
        VisitSchedule::Explicit(explicit) => {
            let dates = &explicit.timestamps;
            ensure!(
                !dates.is_empty() && dates.len() <= 168,
                "visit_schedule.timestamps needs 1..=168 explicit visits"
            );
            ensure!(
                dates.iter().all(|&t| t > 0) && dates.windows(2).all(|a| a[0] < a[1]),
                "visit_schedule.timestamps must be sorted, positive and distinct"
            );
        }
    }
    Ok(())
}

pub(super) fn shifts(options: &Options, start: i64, finish: i64) -> Result<Vec<Shift>> {
    let Some(calendar) = &options.visit_schedule else {
        let mut result = Vec::new();
        let mut now = start;
        while now < finish {
            let hours = if options.shift_pattern.is_empty() {
                options.shift_hours
            } else {
                options.shift_pattern[result.len() % options.shift_pattern.len()]
            };
            let end = now.saturating_add(hours * HOUR).min(finish);
            result.push(Shift {
                start: now,
                end,
                visit_at_start: true,
                visit_at_end: true,
            });
            now = end;
        }
        return Ok(result);
    };
    ensure!(
        options.shift_pattern.is_empty(),
        "visit_schedule cannot be combined with shift_pattern"
    );
    let visits = match calendar {
        VisitSchedule::Interval(interval) => {
            ensure!(
                (1..=168).contains(&interval.interval_hours),
                "visit_schedule.interval_hours must be 1..=168",
            );
            let step = interval.interval_hours * HOUR;
            (0..=((finish - start) / step))
                .map(|i| start + i * step)
                .collect()
        }
        VisitSchedule::Weekly(weekly) => weekly.timestamps(start, finish)?,
        VisitSchedule::Explicit(explicit) => {
            let dates = &explicit.timestamps;
            ensure!(
                !dates.is_empty() && dates.len() <= 168,
                "visit_schedule.timestamps needs 1..=168 explicit visits"
            );
            ensure!(
                dates.iter().all(|time| (start..=finish).contains(time))
                    && dates.windows(2).all(|a| a[0] < a[1]),
                "visit_schedule.timestamps must be sorted, distinct and within the planning period"
            );
            dates.clone()
        }
    };
    let mut points = BTreeMap::from([(start, false), (finish, false)]);
    points.extend(visits.into_iter().map(|t| (t, true)));
    let points: Vec<_> = points.into_iter().collect();
    Ok(points
        .windows(2)
        .map(|p| Shift {
            start: p[0].0,
            end: p[1].0,
            visit_at_start: p[0].1,
            visit_at_end: p[1].1,
        })
        .collect())
}
