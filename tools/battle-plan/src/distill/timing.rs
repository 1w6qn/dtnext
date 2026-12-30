use super::ordering::Slot;
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Distribution(pub(super) Vec<i64>);

impl Serialize for Distribution {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut values = self.0.clone();
        values.sort_unstable();
        let n = values.len();
        if n == 0 {
            return json!({"n":0}).serialize(serializer);
        }
        let median = (values[(n - 1) / 2] as f64 + values[n / 2] as f64) / 2.;
        let negative = values.partition_point(|&v| v < 0);
        let zero = values.partition_point(|&v| v <= 0) - negative;
        json!({"n":n,"min":values[0],"p10":values[n.div_ceil(10)-1],"median":median,
            "p90":values[(9*n).div_ceil(10)-1],"max":values[n-1],"negative":negative,"zero":zero})
        .serialize(serializer)
    }
}

#[derive(Default, Serialize)]
struct Fields {
    rows: usize,
    observed_tick: usize,
    possible_direct_field: usize,
}

#[derive(Default)]
pub(super) struct Sample {
    pub version: String,
    pub stage: String,
    pub close: &'static str,
    pub resource_version: bool,
    pub broken: bool,
    fields: BTreeMap<&'static str, Fields>,
    pub(super) spawn: Vec<Option<u32>>,
    pub(super) dynamic: super::dynamic::Capture,
    pub(super) clock: super::anchors::Capture,
    pub(super) projection: super::projection::Capture,
    pub(super) hp_threshold: super::thresholds::Capture,
    last: Option<(&'static str, Option<u32>)>,
    end: Option<u32>,
    ends: usize,
    late_exit: bool,
}

impl Sample {
    pub fn record(
        &mut self,
        ty: &str,
        kind: Option<&str>,
        observed: Option<u32>,
        possible_direct: bool,
        wall: Option<u64>,
    ) {
        let phase = match ty {
            "event" => match kind {
                Some("spawn") => "spawn",
                Some("kill") => "kill",
                Some("leak") => "leak",
                Some("enemy_finish") => "enemy_finish",
                Some("deploy") => "deploy",
                Some("withdraw") => "withdraw",
                Some("skill_manual") => "skill_manual",
                Some("skill_cast") => "skill_cast",
                Some("damage") => "damage",
                Some("heal") => "heal",
                Some("char_finish") => "char_finish",
                _ => "other_event",
            },
            "meta" => "meta",
            "meta_update" => "meta_update",
            "tick" => "tick",
            "battle_end" => "battle_end",
            "aggregate" => "aggregate",
            "end" => "end",
            _ => "other",
        };
        self.clock.record(phase, wall, observed);
        let counts = self.fields.entry(phase).or_default();
        counts.rows += 1;
        counts.observed_tick += usize::from(observed.is_some());
        counts.possible_direct_field += usize::from(possible_direct);
        match phase {
            "spawn" => self.spawn.push(observed),
            "kill" | "leak" | "enemy_finish" => {
                self.late_exit |= self.ends > 0;
                self.last = Some((phase, observed));
            }
            "battle_end" => {
                self.end = observed;
                self.ends += 1;
            }
            _ => {}
        }
    }

    fn pair(&self) -> Result<(&'static str, i64), &'static str> {
        if self.broken {
            return Err("broken_record");
        }
        if self.ends == 0 {
            return Err("no_battle_end");
        }
        if self.ends > 1 || self.late_exit {
            return Err("ambiguous_end");
        }
        let (kind, last) = self.last.ok_or("no_enemy_exit")?;
        let (Some(first), Some(last)) = (last, self.end) else {
            return Err("missing_observed_tick");
        };
        Ok((kind, i64::from(last) - i64::from(first)))
    }
}

#[derive(Default, Serialize)]
struct Exits {
    delta: Distribution,
    by_last_exit: BTreeMap<&'static str, Distribution>,
    unpaired: BTreeMap<&'static str, usize>,
}

impl Exits {
    fn add(&mut self, sample: &Sample) -> Option<(&'static str, i64)> {
        match sample.pair() {
            Ok((kind, delta)) => {
                self.delta.0.push(delta);
                self.by_last_exit.entry(kind).or_default().0.push(delta);
                Some((kind, delta))
            }
            Err(reason) => {
                *self.unpaired.entry(reason).or_default() += 1;
                None
            }
        }
    }
}

#[derive(Default, Serialize)]
struct PairedStage {
    delta: Distribution,
    by_exit: BTreeMap<&'static str, usize>,
    closed_by: BTreeMap<&'static str, usize>,
    excluded_pairs: usize,
}

#[derive(Default, Serialize)]
struct Version {
    files: usize,
    missing_resource_version: usize,
    excluded_files: usize,
    excluded_pairs: usize,
    exit_to_battle_end: Exits,
    paired_by_stage: BTreeMap<String, PairedStage>,
}

#[derive(Default, Serialize)]
pub(super) struct Overview {
    by_client_version: BTreeMap<String, Version>,
    fields_by_phase: BTreeMap<&'static str, Fields>,
}

impl Overview {
    pub fn add(&mut self, sample: &Sample, excluded: bool) {
        let bucket = |s: &str| {
            if s.is_empty() {
                "unknown".to_owned()
            } else {
                s.to_owned()
            }
        };
        let version = self
            .by_client_version
            .entry(bucket(&sample.version))
            .or_default();
        version.files += 1;
        version.missing_resource_version += usize::from(!sample.resource_version);
        version.excluded_files += usize::from(excluded);
        for (&phase, found) in &sample.fields {
            let total = self.fields_by_phase.entry(phase).or_default();
            total.rows += found.rows;
            total.observed_tick += found.observed_tick;
            total.possible_direct_field += found.possible_direct_field;
        }
        if let Some((kind, delta)) = version.exit_to_battle_end.add(sample) {
            version.excluded_pairs += usize::from(excluded);
            let stage = version
                .paired_by_stage
                .entry(bucket(&sample.stage))
                .or_default();
            stage.excluded_pairs += usize::from(excluded);
            stage.delta.0.push(delta);
            *stage.by_exit.entry(kind).or_default() += 1;
            let reason = if sample.close.is_empty() {
                "missing_end"
            } else {
                sample.close
            };
            *stage.closed_by.entry(reason).or_default() += 1;
        }
    }

    pub fn report(&self) -> Value {
        let rows = self
            .fields_by_phase
            .values()
            .map(|s| s.possible_direct_field)
            .sum::<usize>();
        json!({"scope":"all_files_observations_only","by_client_version":self.by_client_version,
            "fields_by_phase":self.fields_by_phase,"possible_direct_rows":rows,
            "direct_frame_evidence":if self.fields_by_phase.is_empty() {"no_rows"} else if rows==0 {"none_found"} else {"unverified_fields"},
            "checked_fields":["tick","frame","frameIndex","logicTick","logicFrame","logicalTick","logicalFrame","eventTick","eventFrame","battleTick"]})
    }
}

#[derive(Default, Serialize)]
struct Intervals {
    battles: usize,
    planned: Distribution,
    observed: Distribution,
    observed_minus_planned: Distribution,
}

#[derive(Default, Serialize)]
pub(super) struct Timing {
    exit_to_battle_end: Exits,
    compatible_prefixes: usize,
    skipped_wave_or_tie_boundaries: usize,
    missing_spawn_ticks: usize,
    spawn_intervals: BTreeMap<&'static str, Intervals>,
}

impl Timing {
    pub fn add(&mut self, sample: &Sample, slots: Option<&[Slot]>) -> Option<Value> {
        let exit = self
            .exit_to_battle_end
            .add(sample)
            .map(|(kind, delta)| json!({"last_exit":kind,"observed_tick_delta":delta}));
        let Some(slots) = slots else { return exit };
        self.compatible_prefixes += 1;
        let mut used = BTreeSet::new();
        for (i, pair) in sample.spawn.windows(2).enumerate() {
            let Some((kind, planned)) = Slot::interval(slots, i) else {
                self.skipped_wave_or_tie_boundaries += 1;
                continue;
            };
            let (Some(a), Some(b)) = (pair[0], pair[1]) else {
                self.missing_spawn_ticks += 1;
                continue;
            };
            let observed = i64::from(b) - i64::from(a);
            let data = self.spawn_intervals.entry(kind).or_default();
            data.battles += usize::from(used.insert(kind));
            data.observed.0.push(observed);
            data.planned.0.push(i64::from(planned));
            data.observed_minus_planned
                .0
                .push(observed - i64::from(planned));
        }
        exit
    }
}
