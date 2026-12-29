use serde::{Deserialize, Serialize};

use crate::reset::latest_game_day_start;

use super::Investigation;

#[derive(Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Harvest {
    #[serde(deserialize_with = "crate::activities::side_story::act25side::default_on_null")]
    harveness_timeline: Vec<i64>,
    pub additional_harvest: i64,
    current_rate: i64,
    pub prepared_rate: i64,
    last_harveness_ts: i64,
}

impl Default for Harvest {
    fn default() -> Self {
        Self {
            harveness_timeline: Vec::new(),
            additional_harvest: 0,
            current_rate: -1,
            prepared_rate: -1,
            last_harveness_ts: 0,
        }
    }
}

#[derive(Default, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Farm {
    through: i64,
    next_at: Option<i64>,
    rate_at: Option<i64>,
}

fn accrue(timeline: &mut Vec<i64>, clock: &mut Farm, interval: i64, end: i64, limit: usize) {
    if interval > 0 && timeline.len() < limit {
        let mut due = clock
            .next_at
            .unwrap_or_else(|| clock.through.saturating_add(interval));
        while due <= end && timeline.len() < limit {
            timeline.push(due);
            due = due.saturating_add(interval);
        }
        clock.next_at = (timeline.len() < limit).then_some(due);
    }
    clock.through = end;
}

fn run(
    timeline: &mut Vec<i64>,
    clock: &mut Farm,
    current: &mut i64,
    prepared: i64,
    data: &Investigation,
    end: i64,
) {
    let mut interval = data.farm.get(current).copied().unwrap_or(0);
    if let Some(at) = clock.rate_at.filter(|&at| at <= end) {
        if at > clock.through {
            accrue(timeline, clock, interval, at, data.reward_limit);
        }
        let next_interval = data.farm.get(&prepared).copied().unwrap_or(0);
        // 保留跨 04:00 时已完成的部分转化。
        if let Some(due) = clock.next_at.filter(|_| interval > 0) {
            let remaining = due.saturating_sub(at).clamp(0, interval);
            clock.next_at = Some(at + (remaining * next_interval + interval - 1) / interval);
        }
        *current = prepared;
        clock.rate_at = None;
        interval = next_interval;
    }
    accrue(timeline, clock, interval, end, data.reward_limit);
}

pub(super) fn advance(harvest: &mut Harvest, clock: &mut Farm, data: &Investigation, now: i64) {
    let end = now.min(data.end);
    if clock.through == 0 {
        // 导入档已有的时间线同时包含已完成和待完成的转化。
        clock.next_at = harvest
            .harveness_timeline
            .iter()
            .copied()
            .find(|&at| at > end);
        harvest.harveness_timeline.retain(|&at| at <= end);
        clock.through = end;
    } else {
        harvest.harveness_timeline.retain(|&at| at <= clock.through);
    }
    if end < clock.through {
        return;
    }
    run(
        &mut harvest.harveness_timeline,
        clock,
        &mut harvest.current_rate,
        harvest.prepared_rate,
        data,
        end,
    );
}

pub(super) fn prepare(harvest: &mut Harvest, clock: &mut Farm, rate: i64, now: i64) {
    harvest.prepared_rate = rate.min(300);
    clock.rate_at = Some(latest_game_day_start(now) + 86_400);
}

pub(super) fn project(harvest: &mut Harvest, clock: &Farm, data: &Investigation) {
    if clock.through == 0 || clock.through >= data.end {
        return;
    }
    let mut forecast = clock.clone();
    let mut rate = harvest.current_rate;
    run(
        &mut harvest.harveness_timeline,
        &mut forecast,
        &mut rate,
        harvest.prepared_rate,
        data,
        data.end,
    );
}

pub(super) fn collect(harvest: &mut Harvest, now: i64) -> (i64, i64) {
    let count = harvest.harveness_timeline.len() as i64;
    let additional = std::mem::take(&mut harvest.additional_harvest);
    harvest.harveness_timeline.clear();
    if count > 0 || additional > 0 {
        harvest.last_harveness_ts = now;
    }
    (count, additional)
}
