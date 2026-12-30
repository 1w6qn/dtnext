use super::{Observed, Schedule, ordering::Slot, timing::Distribution};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) struct Reading {
    pub wall: u64,
    pub callback: u32,
}

#[derive(Default)]
pub(super) struct Capture {
    births: Vec<Option<Reading>>,
    leaks: Vec<(String, Reading)>,
    tail: Vec<Option<Reading>>,
    last: Option<(&'static str, usize)>,
    terminal: Option<(&'static str, u32)>,
    ambiguous: bool,
}

impl Capture {
    pub(super) fn record(&mut self, phase: &'static str, wall: Option<u64>, callback: Option<u32>) {
        let reading = wall
            .zip(callback)
            .map(|(wall, callback)| Reading { wall, callback });
        match phase {
            "spawn" => {
                self.births.push(reading);
                self.tail.clear();
                self.last = None;
                self.ambiguous |= self.terminal.is_some();
            }
            "battle_end" | "aggregate" => {
                if let Some(tick) = callback {
                    self.ambiguous |= self.terminal.is_some_and(|(_, old)| old != tick);
                    if self.terminal.is_none() || phase == "battle_end" {
                        self.terminal = Some((phase, tick));
                    }
                }
            }
            "meta" | "meta_update" | "tick" | "end" | "other" => {}
            _ => {
                if matches!(phase, "kill" | "leak" | "enemy_finish") {
                    self.last = Some((phase, self.tail.len()));
                    self.ambiguous |= self.terminal.is_some();
                }
                self.tail.push(reading);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Span {
    pub rate: u32,
    pub n: usize,
    pub low: i128,
    pub high: i128,
}

impl Span {
    // 匀速时任意两个锚点的帧差可按毫秒间隔取整，当且仅当偏移量极差小于半帧。
    fn suffix(rate: u32, births: &[Reading], ticks: &[u32]) -> Self {
        let mut span = Self {
            rate,
            n: 0,
            low: i128::MAX,
            high: i128::MIN,
        };
        for (point, tick) in births.iter().zip(ticks).rev() {
            let d = i128::from(point.wall) * i128::from(rate) - 1000 * i128::from(*tick);
            let (lo, hi) = (d.min(span.low), d.max(span.high));
            if hi - lo >= 500 {
                break;
            }
            span.low = lo;
            span.high = hi;
            span.n += 1;
        }
        span
    }

    pub(super) fn range(&self, r: &Reading) -> (i128, i128) {
        let time = i128::from(r.wall) * i128::from(self.rate);
        (
            (time - self.high + 500).div_euclid(1000),
            (time - self.low + 500).div_euclid(1000),
        )
    }
}

#[derive(Default, Serialize)]
pub(super) struct Check {
    sampled_battles: usize,
    excluded: BTreeMap<&'static str, usize>,
    strict_pairs: u64,
    candidate_rates: BTreeMap<u32, usize>,
    terminal_by_source_and_exit: BTreeMap<String, Distribution>,
    consistent_terminal_by_source_and_exit: BTreeMap<String, Distribution>,
    rejected_tail: BTreeMap<&'static str, usize>,
}

impl Check {
    pub(super) fn add(
        &mut self,
        c: &Capture,
        s: &Schedule,
        observed: &Observed,
        compatible: bool,
    ) -> Option<Value> {
        let mut skip = |k: &'static str| {
            *self.excluded.entry(k).or_default() += 1;
            None
        };
        if s.random || !compatible {
            return skip("unaligned_or_random");
        }
        let Some(slots) = s.slots.as_deref() else {
            return skip("missing_schedule");
        };
        let (births, ticks, span) = match c.window(slots) {
            Ok(w) => w,
            Err(err) => return skip(err),
        };
        let start = ticks.len() - span.n;
        let pairs = span.n as u64 * (span.n - 1) as u64 / 2;
        let mut lag = Distribution::default();
        for (p, t) in births[start..].iter().zip(&ticks[start..]) {
            lag.0.push(i64::from(p.callback) - i64::from(*t));
        }
        self.sampled_battles += 1;
        self.strict_pairs += pairs;
        *self.candidate_rates.entry(span.rate).or_default() += 1;
        let mut row = json!({"rate":span.rate,"first_index":start,"anchors":span.n,"pairs":pairs,
            "max_interval_error_milli_frames":(span.high-span.low) as u32,"callback_lag":lag});
        let estimate = (|| {
            if c.ambiguous
                || observed.spawned != observed.finished
                || observed.nonstandard_finishes != 0
            {
                return Err("ambiguous_finish");
            }
            if lag.0.iter().any(|v| *v < 0) {
                return Err("early_spawn_callback");
            }
            let (kind, i) = c.last.ok_or("no_exit_after_final_spawn")?;
            let (source, end) = c.terminal.ok_or("missing_terminal")?;
            let mut last = births.last().unwrap().wall;
            let mut tail = Distribution::default();
            let mut exit = None;
            for point in &c.tail[..=i] {
                let r = point.ok_or("missing_event_clock")?;
                if r.wall < last {
                    return Err("event_time_reversed");
                }
                last = r.wall;
                let (low, high) = span.range(&r);
                if high > i128::from(r.callback) {
                    return Err("event_before_projection");
                }
                tail.0
                    .push(i64::try_from(i128::from(r.callback) - low).map_err(|_| "bad_clock")?);
                exit = Some((low, high));
            }
            let (low, high) = exit.unwrap();
            if low != high {
                return Err("exit_estimates_disagree");
            }
            let tick = u32::try_from(low).map_err(|_| "bad_clock")?;
            if tick > end {
                return Err("terminal_before_projection");
            }
            let delta = end - tick;
            let consistent = span.n >= 3 && tail.0.iter().max() <= lag.0.iter().max();
            if consistent {
                self.consistent_terminal_by_source_and_exit
                    .entry(format!("{source}:{kind}"))
                    .or_default()
                    .0
                    .push(i64::from(delta));
            }
            self.terminal_by_source_and_exit
                .entry(format!("{source}:{kind}"))
                .or_default()
                .0
                .push(i64::from(delta));
            Ok(
                json!({"source":source,"last_exit":kind,"projected_exit_tick":tick,
                "consistent_tail":consistent,"terminal_observation":end,"difference":delta,"event_lag_upper_bound":tail}),
            )
        })();
        match estimate {
            Ok(v) => row["terminal_hypothesis"] = v,
            Err(reason) => {
                *self.rejected_tail.entry(reason).or_default() += 1;
                row["terminal_excluded"] = reason.into();
            }
        }
        Some(row)
    }
}

impl Capture {
    pub(super) fn leak(&mut self, id: &str, wall: u64, callback: u32) {
        self.leaks.push((id.into(), Reading { wall, callback }));
    }

    pub(super) fn window(
        &self,
        slots: &[Slot],
    ) -> Result<(Vec<Reading>, Vec<u32>, Span), &'static str> {
        if slots.len() != self.births.len()
            || slots.len() < 2
            || slots.last().is_none_or(|p| p.wave != 0)
        {
            return Err("requires_complete_single_wave");
        }
        let Some(births) = self.births.iter().copied().collect::<Option<Vec<_>>>() else {
            return Err("missing_clock");
        };
        if births
            .windows(2)
            .any(|p| p[0].wall > p[1].wall || p[0].callback > p[1].callback)
        {
            return Err("clock_reversed");
        }
        let mut ticks: Vec<_> = slots.iter().map(|s: &Slot| s.reservation_tick).collect();
        ticks.sort_unstable();
        let mut spans =
            [30, 60, 120, 240, 480, 960].map(|rate| Span::suffix(rate, &births, &ticks));
        spans.sort_by_key(|s| std::cmp::Reverse(s.n));
        let span = spans[0];
        if span.n < 2 || span.n == spans[1].n {
            return Err("no_unique_constant_speed_suffix");
        }
        Ok((births, ticks, span))
    }

    pub(super) fn unopposed(
        &self,
        s: &crate::Stage,
        budget: &dtnext_plan_stream::Budget,
    ) -> Option<Vec<Option<u32>>> {
        if self.leaks.is_empty()
            || s.waves.len() != 1
            || s.waves[0].spawns.len() != self.births.len()
            || !s.draws.is_empty()
            || self.window(&Slot::collect(s)).ok()?.2.n < 3
        {
            return None;
        }
        let ids: std::collections::BTreeSet<_> = self.leaks.iter().map(|(id, _)| id).collect();
        Some(
            s.waves[0]
                .spawns
                .iter()
                .map(|a| {
                    if !ids.contains(&s.enemies[a.enemy].id) || budget.should_stop() {
                        return None;
                    }
                    crate::sim::unopposed_exit(
                        s,
                        *a,
                        s.rules.timeout.min(crate::stage::MAX_TIME),
                        budget,
                    )
                })
                .collect(),
        )
    }

    pub(super) fn travel(&self, s: &Schedule, obs: &Observed) -> Option<Value> {
        let arrivals = s.arrivals.as_ref()?;
        let order = s.order.as_ref()?;
        if s.random || obs.nonstandard_finishes > 0 {
            return None;
        }
        let slots = s.slots.as_deref()?;
        let sequence = super::ordering::dispatch(slots);
        if !sequence
            .iter()
            .map(|&i| &order[i])
            .eq(obs.spawn_order.iter())
        {
            return None;
        }
        let (births, ticks, span) = self.window(slots).ok()?;
        let start = births.len() - span.n;
        let lag = births[start..]
            .iter()
            .zip(&ticks[start..])
            .map(|(r, t)| r.callback.checked_sub(*t))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .max()?;
        let mut rows = Vec::new();
        for (id, r) in &self.leaks {
            if r.wall < births[start].wall {
                continue;
            }
            let (low, high) = span.range(r);
            let Ok(projected) = u32::try_from(low) else {
                continue;
            };
            if low != high || !r.callback.checked_sub(projected).is_some_and(|d| d <= lag) {
                continue;
            }
            let candidates = arrivals.iter().enumerate().filter_map(|(i, &exit)| {
                let exit = exit?;
                (order[i] == *id && slots[i].reservation_tick <= projected).then_some((i, exit))
            });
            let Some(closest) = candidates
                .clone()
                .map(|(_, exit)| exit.abs_diff(projected))
                .min()
            else {
                continue;
            };
            let closest = candidates
                .filter(|(_, t)| t.abs_diff(projected) == closest)
                .map(|(i, exit)| {
                    json!({"slot":i,"spawn":slots[i].reservation_tick,"unopposed_exit":exit,
                    "delta":i64::from(projected)-i64::from(exit)})
                })
                .collect::<Vec<_>>();
            rows.push(
                json!({"enemy":id,"callback":r.callback,"projected":projected,"closest":closest}),
            );
        }
        (!rows.is_empty()).then(
            || json!({"order":"fragment_partition","rate":span.rate,"anchors":span.n,"leaks":rows}),
        )
    }
}
