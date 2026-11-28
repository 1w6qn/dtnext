use std::collections::BTreeMap;

use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

use super::{encode, json_error, rows, strings, Content, Progress, EXT};
use crate::ext::{ext_get, ext_set};
use crate::RuleError;

const SECONDS_PER_HOUR: i64 = 3600;

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Production {
    pub(super) rate: BTreeMap<String, i64>,
    product: BTreeMap<String, i64>,
    pub(super) refresh_ts: i64,
    pub(super) harvest_ts: i64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct ProductionClock {
    cursor: i64,
    // 以件·秒/小时累积，客户端 rate 和 product 始终为整数。
    partial: BTreeMap<String, i64>,
    remainder: BTreeMap<String, i64>,
    interval_rates: BTreeMap<String, i64>,
}

pub(super) fn accrue(
    state: &mut PlayerState,
    content: &Content<'_>,
    production: &mut Production,
    now: i64,
) -> Result<(), RuleError> {
    let tick = content
        .constants
        .i64("ProduceCd")
        .filter(|tick| *tick > 0)
        .ok_or_else(|| RuleError::internal("次生预案生产周期缺失"))?;
    let max_age = content
        .constants
        .i64("EfficiencyDurationMax")
        .filter(|age| *age >= tick)
        .ok_or_else(|| RuleError::internal("次生预案仓储上限缺失"))?;
    let stop = now.min(content.end.saturating_add(1));
    let mut clock = ext_get(state, &[EXT, "productionClock"])
        .map(serde_json::from_value::<ProductionClock>)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_else(|| ProductionClock {
            cursor: production.refresh_ts.max(content.start),
            ..Default::default()
        });
    if stop <= clock.cursor {
        return Ok(());
    }
    if stop - clock.cursor > max_age.saturating_add(tick) {
        // 生产再久也只能积存 max_age，跳过已经必然溢出的早期时段。
        let floor = stop - max_age;
        clock.cursor = floor - (floor - production.refresh_ts).rem_euclid(tick);
        production.refresh_ts = clock.cursor;
        clock.partial.clear();
        clock.remainder.clear();
        clock.interval_rates.clear();
    }

    let next_tick = production.refresh_ts.saturating_add(tick);
    if stop < next_tick {
        clock.add_time(&production.rate, stop - clock.cursor);
    } else {
        clock.add_time(&production.rate, next_tick - clock.cursor);
        let full_ticks = (stop - next_tick) / tick;
        clock.add_time(&production.rate, full_ticks * tick);
        for (id, amount) in std::mem::take(&mut clock.partial) {
            let amount = amount.saturating_add(clock.remainder.remove(&id).unwrap_or(0));
            let cap = clock
                .interval_rates
                .get(&id)
                .copied()
                .unwrap_or(0)
                .saturating_mul(max_age)
                / SECONDS_PER_HOUR;
            let current = production.product.entry(id.clone()).or_default();
            // 降低产线效率不会销毁已交付库存。
            let room = cap.max(*current) - *current;
            *current += (amount / SECONDS_PER_HOUR).min(room);
            if *current < cap {
                clock.remainder.insert(id, amount % SECONDS_PER_HOUR);
            }
        }
        clock.interval_rates.clear();
        production.refresh_ts = next_tick + full_ticks * tick;
        clock.add_time(&production.rate, stop - production.refresh_ts);
    }
    clock.cursor = stop;
    ext_set(state, &[EXT, "productionClock"], encode(&clock)?)?;
    Ok(())
}

impl ProductionClock {
    fn add_time(&mut self, rates: &BTreeMap<String, i64>, elapsed: i64) {
        if elapsed <= 0 {
            return;
        }
        for (id, &rate) in rates.iter().filter(|(_, rate)| **rate > 0) {
            let amount = self.partial.entry(id.clone()).or_default();
            *amount = amount.saturating_add(rate.saturating_mul(elapsed));
            let highest = self.interval_rates.entry(id.clone()).or_default();
            *highest = (*highest).max(rate);
        }
    }
}

pub(super) fn sync_rate(content: &Content<'_>, progress: &mut Progress) {
    let rates = &mut progress.production.rate;
    rates.values_mut().for_each(|rate| *rate = 0);
    for stage in strings(content.constants.list("NormalStageIds")) {
        if let Some(rate) = progress
            .stage
            .get(stage)
            .and_then(|stage| stage.rate.as_ref())
        {
            for (id, value) in rate {
                let total = rates.entry(id.clone()).or_default();
                *total = total.saturating_add(*value).min(i32::MAX.into());
            }
        }
    }
    for row in rows(content.constants.list("ProductMaxEfficiencyDict")) {
        if let (Some(id), Some(max)) = (row.str("Key"), row.i64("Value")) {
            if let Some(rate) = rates.get_mut(id) {
                *rate = (*rate).min(max.max(0));
            }
        }
    }
}

pub(super) fn harvest(production: &mut Production, now: i64) -> BTreeMap<String, i64> {
    production.harvest_ts = production.harvest_ts.max(now);
    production
        .product
        .iter_mut()
        .filter_map(|(id, amount)| (*amount > 0).then(|| (id.clone(), std::mem::take(amount))))
        .collect()
}
