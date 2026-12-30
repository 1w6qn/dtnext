use super::{
    Observed, Sample, Schedule,
    anchors::{self, Reading, Span},
    damage::Hit,
    ordering::dispatch,
    timing::Distribution,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::BTreeMap, mem};

type Key = (String, i32);
type Roster = Vec<(String, u64)>;
type Check<T> = Result<T, &'static str>;

#[derive(Clone, Copy)]
pub(super) enum Event {
    Spawn,
    Exit(&'static str),
    Hit(usize, u64, u64),
    Cast(u64),
    Other,
}

struct Point {
    seq: u64,
    time: Reading,
    event: Event,
}

#[derive(Default)]
pub(super) struct Capture {
    key: Option<Key>,
    roster: Option<Roster>,
    operation_ids: Vec<String>,
    invalid: Option<&'static str>,
    events: Vec<Point>,
    terminal: Option<(&'static str, u32)>,
}

fn roster(squad: &Value) -> Option<Roster> {
    let entries = squad.as_array()?;
    if entries.is_empty() {
        return None;
    }
    entries
        .iter()
        .map(|v| {
            let id = v["id"].as_str()?.strip_prefix("char_")?;
            Some((id.to_owned(), v["level"].as_u64()?))
        })
        .collect()
}

impl Capture {
    pub(super) fn open(
        &mut self,
        stage: String,
        seed: Option<i32>,
        partial: Option<bool>,
        clock: &Value,
        squad: &Value,
    ) {
        self.key = seed.map(|n| (stage, n));
        self.roster = roster(squad);
        if partial != Some(false) || self.key.is_none() {
            self.invalid = Some("incomplete_initial_metadata");
        } else if clock
            != "capturedAtMs: native entry wall clock; observedTick/Time: deferred callback observation"
        {
            self.invalid = Some("clock_semantics_unconfirmed");
        }
    }

    pub(super) fn update(&mut self, seed: Option<i32>, start: Option<bool>, squad: &Value) {
        if start == Some(true)
            || seed.is_some_and(|n| self.key.as_ref().is_none_or(|k| k.1 != n))
            || (!squad.is_null() && roster(squad) != self.roster)
        {
            self.key = None;
            self.invalid = Some("changed_metadata");
        }
    }

    pub(super) fn operation(&mut self, source: Option<&str>) {
        // 原始统计只保留干员 ID，同局关联还须核对箱子等装置的操作身份。
        if let Some(id) = source
            .filter(|s| s.starts_with("char_") || s.starts_with("trap_") || s.starts_with("token_"))
        {
            self.operation_ids.push(id.to_owned());
        }
    }

    pub(super) fn event(&mut self, seq: u64, wall: Option<u64>, tick: Option<u64>, event: Event) {
        if self.invalid.is_some() {
            return;
        }
        let Some((wall, callback)) = wall.zip(tick.and_then(|v| v.try_into().ok())) else {
            self.invalid = Some("missing_event_clock");
            return;
        };
        if self.terminal.is_some() {
            self.invalid = Some("event_after_terminal");
        } else if self
            .events
            .last()
            .is_some_and(|p| p.time.wall > wall || p.time.callback > callback)
        {
            self.invalid = Some("event_clock_reversed");
        } else {
            self.events.push(Point {
                seq,
                time: Reading { wall, callback },
                event,
            });
        }
    }

    pub(super) fn terminal(&mut self, kind: &'static str, tick: Option<u64>) {
        if self.terminal.is_some() {
            self.invalid = Some("multiple_terminals");
        }
        self.terminal = tick.and_then(|v| u32::try_from(v).ok()).map(|v| (kind, v));
        if self.terminal.is_none() {
            self.invalid = Some("missing_terminal_clock");
        }
    }
}

struct Control {
    clock: anchors::Capture,
    trace: Capture,
    hp_threshold: super::thresholds::Capture,
    obs: Observed,
}

#[derive(Default)]
pub(super) struct Controls(BTreeMap<Key, Vec<Control>>);

impl Controls {
    pub(super) fn remember(&mut self, sample: &mut Sample, obs: Observed) {
        let trace = &sample.projection;
        if let Some(key) = &trace.key
            && trace.roster.is_some()
            && !obs.operations.is_empty()
        {
            self.0.entry(key.clone()).or_default().push(Control {
                clock: mem::take(&mut sample.clock),
                trace: mem::take(&mut sample.projection),
                hp_threshold: mem::take(&mut sample.hp_threshold),
                obs,
            });
        }
    }

    pub(super) fn paired_thresholds(
        &self,
        sample: &Sample,
        obs: &Observed,
    ) -> Option<(&Observed, &super::thresholds::Capture)> {
        let control = self.paired(&sample.projection, obs)?;
        Some((&control.obs, &control.hp_threshold))
    }

    fn paired(&self, trace: &Capture, obs: &Observed) -> Option<&Control> {
        if !obs.aggregate
            || obs.battle_end
            || trace.roster.is_none()
            || obs.operations.is_empty()
            || trace.operation_ids.len() != obs.operations.len()
            || obs.operations.iter().any(|op| {
                op["kind"] == "deploy"
                    && ["row", "col", "direction"].iter().any(|k| !op[*k].is_i64())
            })
        {
            return None;
        }
        let mut matches = self.0.get(trace.key.as_ref()?)?.iter().filter(|other| {
            other.trace.roster == trace.roster
                && other.obs.operations == obs.operations
                && other.trace.operation_ids == trace.operation_ids
        });
        let found = matches.next()?;
        matches.next().is_none().then_some(found)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
struct Bounds {
    low: u32,
    high: u32,
}

impl Bounds {
    fn project(span: Span, reading: Reading) -> Check<Self> {
        let (lo, hi) = span.range(&reading);
        let low = u32::try_from(lo).map_err(|_| "projection_out_of_range")?;
        let high = u32::try_from(hi).map_err(|_| "projection_out_of_range")?;
        if reading.callback < low {
            return Err("callback_before_projection");
        }
        Ok(Self { low, high })
    }

    fn difference(self, earlier: Self) -> Self {
        Self {
            low: self.low.saturating_sub(earlier.high),
            high: self.high.saturating_sub(earlier.low),
        }
    }
}

struct Window {
    span: Span,
    first: usize,
    last: usize,
    anchored_until: usize,
    exit: Option<(usize, String)>,
    info: Value,
}

impl Window {
    fn fit(
        schedule: &Schedule,
        obs: &Observed,
        clock: &anchors::Capture,
        trace: &Capture,
    ) -> Check<Self> {
        if let Some(reason) = trace.invalid {
            return Err(reason);
        }
        let (source, terminal) = trace.terminal.ok_or("missing_terminal")?;
        if schedule.random || obs.nonstandard_finishes != 0 || obs.spawned != obs.finished {
            return Err("random_or_unbalanced");
        }
        let order = schedule.order.as_deref().ok_or("unknown_order")?;
        let slots = schedule.slots.as_deref().ok_or("unknown_slots")?;
        if !dispatch(slots)
            .into_iter()
            .map(|i| &order[i])
            .eq(&obs.spawn_order)
        {
            return Err("mismatched_reservations");
        }
        let (births, ticks, span) = clock.window(slots)?;
        let offset = births.len() - span.n;
        let first_tick = ticks[offset];
        let last_tick = ticks[ticks.len() - 1];
        let distinct = 1 + ticks[offset..]
            .windows(2)
            .filter(|pair| pair[0] != pair[1])
            .count();
        if distinct < 3 || last_tick - first_tick < crate::roster::FPS {
            return Err("weak_anchor_span");
        }
        let mut lag_limit = 0;
        for (r, &tick) in births[offset..].iter().zip(&ticks[offset..]) {
            let lag = r.callback.checked_sub(tick).ok_or("early_spawn")?;
            lag_limit = lag_limit.max(lag);
        }
        let events = &trace.events;
        let mut indices = events
            .iter()
            .enumerate()
            .filter_map(|(i, p)| matches!(p.event, Event::Spawn).then_some(i));
        let first = indices.nth(offset).ok_or("missing_anchor")?;
        let anchored_until = indices.last().ok_or("missing_anchor")?;
        let mut uncertain = 0;
        let check = |point: &Point| -> Check<Bounds> {
            let range = Bounds::project(span, point.time)?;
            if point.time.callback - range.low > lag_limit {
                return Err("lag_exceeds_anchor_range");
            }
            Ok(range)
        };
        for point in &events[first..=anchored_until] {
            let bounds = check(point)?;
            uncertain += usize::from(bounds.low != bounds.high);
        }
        let mut info = json!({
            "source":source, "rate":span.rate, "anchor_count":span.n, "distinct_ticks":distinct,
            "anchor_ticks":[first_tick,last_tick],"anchor_seq":[events[first].seq,events[anchored_until].seq],
            "excluded_earlier_spawns":offset,"offset_spread_milli_frames":(span.high-span.low) as u32,
            "anchor_lag_limit":lag_limit,"bracketed_events":anchored_until-first+1,
            "ambiguous_rounding":uncertain,
        });
        // 最后一次出生以后的事件没有右侧锚点，额外检验滞后也不能排除变速。
        let tail = (|| -> Check<(usize, String)> {
            let last = events
                .iter()
                .rposition(|p| matches!(p.event, Event::Exit(_)))
                .ok_or("no_exit")?;
            if last <= anchored_until || terminal < events[last].time.callback {
                return Err("ambiguous_exit");
            }
            for p in &events[anchored_until + 1..=last] {
                check(p)?;
            }
            let exit = &events[last];
            let Event::Exit(kind) = exit.event else {
                unreachable!()
            };
            let bounds = check(exit)?;
            if bounds.high > terminal {
                return Err("early_terminal");
            }
            info["tail_hypothesis"] = json!({
                "kind":kind, "seq":exit.seq, "exit_projection":bounds,
                "exit_callback":exit.time.callback,"terminal_observation":terminal,
                "observed_delta":terminal-exit.time.callback,
                "projected_delta":{"low":terminal-bounds.high,"high":terminal-bounds.low}
            });
            Ok((last, format!("{source}:{kind}")))
        })();
        let exit = match tail {
            Ok(value) => Some(value),
            Err(reason) => {
                info["tail_excluded"] = reason.into();
                None
            }
        };
        let mut last = anchored_until;
        if let Some((i, _)) = &exit {
            last = *i;
            // 末杀回调可先于最后一次伤害。只接纳投影唯一且与末杀相同的连续尾随事件。
            let at = check(&events[last])?;
            if at.low == at.high {
                while let Some(point) = events.get(last + 1)
                    && check(point) == Ok(at)
                    && point.time.callback <= terminal
                {
                    last += 1;
                }
            }
        }
        Ok(Self {
            span,
            first,
            last,
            anchored_until,
            exit,
            info,
        })
    }
}

#[derive(Default, Serialize)]
struct Intervals {
    samples: usize,
    unique: usize,
    observed: Distribution,
    low: Distribution,
    high: Distribution,
}

impl Intervals {
    fn push(&mut self, a: &Moment, b: &Moment) -> Bounds {
        let delta = b.bounds.difference(a.bounds);
        self.samples += 1;
        self.unique += usize::from(delta.low == delta.high);
        self.observed
            .0
            .push(i64::from(b.callback) - i64::from(a.callback));
        self.low.0.push(i64::from(delta.low));
        self.high.0.push(i64::from(delta.high));
        delta
    }
}

#[derive(Clone, Copy)]
struct Moment {
    callback: u32,
    bounds: Bounds,
    tail: bool,
}

#[derive(Default)]
struct Source<'a> {
    hits: Vec<(&'a Hit, Option<Moment>)>,
    previous: Option<(u64, u64, Moment)>,
    intervals: BTreeMap<u32, usize>,
    bracketed: usize,
    in_tail: usize,
}

type Sources<'a> = BTreeMap<&'a str, Source<'a>>;

#[derive(Default, Serialize)]
struct Measurements {
    accepted: usize,
    excluded: BTreeMap<&'static str, usize>,
    rates: BTreeMap<u32, usize>,
    partial_windows: usize,
    bracketed_hits: usize,
    extrapolated_hits: usize,
    bracketed_same_target: Intervals,
    bracketed_cast_to_first_hit: Intervals,
    terminal_after_exit: BTreeMap<String, Intervals>,
}

impl Measurements {
    fn project<'a>(
        &mut self,
        schedule: &Schedule,
        obs: &'a Observed,
        clock: &anchors::Capture,
        trace: &Capture,
    ) -> (Value, Option<Sources<'a>>) {
        let window = match Window::fit(schedule, obs, clock, trace) {
            Ok(w) => w,
            Err(reason) => {
                *self.excluded.entry(reason).or_default() += 1;
                return (json!({"excluded":reason}), None);
            }
        };
        self.accepted += 1;
        *self.rates.entry(window.span.rate).or_default() += 1;
        self.partial_windows += usize::from(
            window.first > 0
                && trace.events[..window.first]
                    .iter()
                    .any(|p| matches!(p.event, Event::Spawn)),
        );
        let mut sources = Sources::new();
        let mut casts = BTreeMap::new();
        let mut info = window.info;
        for (i, point) in trace.events.iter().enumerate() {
            let moment = (window.first..=window.last).contains(&i).then(|| {
                // fit 已逐一检查窗口及可用尾段。
                Moment {
                    callback: point.time.callback,
                    bounds: Bounds::project(window.span, point.time).unwrap(),
                    tail: i > window.anchored_until,
                }
            });
            match point.event {
                Event::Cast(inst) => {
                    if let Some(t) = moment {
                        casts.insert(inst, t);
                    }
                }
                Event::Hit(index, src, dst) => {
                    let hit = &obs.changes.hits[index];
                    if !hit.from_operator || hit.loss <= 0. {
                        continue;
                    }
                    let source = sources.entry(hit.source.as_str()).or_default();
                    source.hits.push((hit, moment));
                    let Some(t) = moment else { continue };
                    if t.tail {
                        self.extrapolated_hits += 1;
                        source.in_tail += 1;
                        continue;
                    }
                    self.bracketed_hits += 1;
                    source.bracketed += 1;
                    if let Some(cast) = casts.remove(&src) {
                        self.bracketed_cast_to_first_hit.push(&cast, &t);
                    }
                    if let Some((old_src, old_dst, a)) = source.previous
                        && old_src == src
                        && old_dst == dst
                    {
                        let d = self.bracketed_same_target.push(&a, &t);
                        if d.low == d.high {
                            *source.intervals.entry(d.low).or_default() += 1;
                        }
                    }
                    source.previous = Some((src, dst, t));
                }
                Event::Exit(_) if window.exit.as_ref().is_some_and(|(index, _)| i == *index) => {
                    let callback = trace.terminal.unwrap().1;
                    self.terminal_after_exit
                        .entry(window.exit.as_ref().unwrap().1.clone())
                        .or_default()
                        .push(
                            &moment.unwrap(),
                            &Moment {
                                callback,
                                bounds: Bounds {
                                    low: callback,
                                    high: callback,
                                },
                                tail: true,
                            },
                        );
                }
                _ => {}
            }
        }
        let mut rows = sources
            .iter()
            .filter(|(_, s)| s.bracketed + s.in_tail > 0)
            .collect::<Vec<_>>();
        rows.sort_by_key(|(id, s)| (Reverse(s.bracketed + s.in_tail), *id));
        info["operators"] = Value::Array(rows.into_iter().take(6).map(|(id,s)| {
            let mut bins = s.intervals.iter().collect::<Vec<_>>();
            bins.sort_by_key(|(interval,n)|(Reverse(**n),**interval));
            bins.truncate(6);
            json!({"id":id,"bracketed":s.bracketed,"extrapolated":s.in_tail,"bracketed_same_target_modes":bins})
        }).collect());
        (info, Some(sources))
    }
}

#[derive(Default, Serialize)]
struct Agreement {
    compared: usize,
    both_bracketed: usize,
    unique_equal: usize,
    bracketed_unique_equal: usize,
    disjoint: usize,
    callback_equal: usize,
}

impl Agreement {
    fn record(&mut self, a: Moment, b: Moment) {
        self.compared += 1;
        let bracketed = !a.tail && !b.tail;
        let same = a.bounds.low == a.bounds.high && a.bounds == b.bounds;
        self.both_bracketed += usize::from(bracketed);
        self.unique_equal += usize::from(same);
        self.bracketed_unique_equal += usize::from(bracketed && same);
        self.disjoint += usize::from(a.bounds.high < b.bounds.low || b.bounds.high < a.bounds.low);
        self.callback_equal += usize::from(a.callback == b.callback);
    }
}

#[derive(Default, Serialize)]
pub(super) struct Study {
    primary: Measurements,
    paired_next_battle: Measurements,
    paired_inputs: usize,
    both_projected: usize,
    mismatched_hit_sequences: usize,
    paired_hits: Agreement,
}

impl Study {
    pub(super) fn add(
        &mut self,
        schedule: &Schedule,
        obs: &Observed,
        sample: &Sample,
        controls: &Controls,
        unique: bool,
    ) -> Value {
        let trace = &sample.projection;
        let (mut info, primary) = self.primary.project(schedule, obs, &sample.clock, trace);
        let Some(other) = controls.paired(trace, obs).filter(|_| unique) else {
            return info;
        };
        self.paired_inputs += 1;
        let (control, secondary) =
            self.paired_next_battle
                .project(schedule, &other.obs, &other.clock, &other.trace);
        info["paired_next_battle"] = control;
        if let (Some(primary), Some(secondary)) = (primary, secondary) {
            self.both_projected += 1;
            let mut actors = Vec::new();
            for (id, a) in primary {
                let Some(b) = secondary.get(id) else {
                    self.mismatched_hit_sequences += 1;
                    continue;
                };
                if !a.hits.iter().map(|h| h.0).eq(b.hits.iter().map(|h| h.0)) {
                    self.mismatched_hit_sequences += 1;
                    continue;
                }
                let mut stats = Agreement::default();
                for ((_, x), (_, y)) in a.hits.iter().zip(&b.hits) {
                    if let (Some(x), Some(y)) = (*x, *y) {
                        self.paired_hits.record(x, y);
                        stats.record(x, y);
                    }
                }
                if stats.compared > 0 {
                    actors.push((id, stats));
                }
            }
            actors.sort_by_key(|(id, s)| (Reverse(s.compared), *id));
            info["paired_hits"] = Value::Array(
                actors
                    .into_iter()
                    .take(6)
                    .map(|(id, stats)| json!({"id":id,"agreement":stats}))
                    .collect(),
            );
        }
        info
    }
}
