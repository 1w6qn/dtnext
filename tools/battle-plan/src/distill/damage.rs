use super::{Observed, Schedule};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

#[derive(PartialEq)]
pub(super) struct Hit {
    pub source: String,
    pub target: String,
    pub from_operator: bool,
    pub kind: &'static str,
    pub critical: bool,
    pub origin: f64,
    pub loss: f64,
}

#[derive(Default, PartialEq)]
struct Incoming {
    by_instance: BTreeMap<u64, f64>,
    incomplete: bool,
}

#[derive(Default, PartialEq)]
pub(super) struct Changes {
    pub hits: Vec<Hit>,
    pub excluded: u64,
    enemies: BTreeMap<String, Incoming>,
}

impl Changes {
    pub fn incoming(&mut self, id: &str, instance: Option<u64>, loss: Option<f64>) {
        let incoming = self.enemies.entry(id.to_owned()).or_default();
        if let (Some(inst), Some(value)) = (instance, loss) {
            *incoming.by_instance.entry(inst).or_default() += value;
        } else {
            incoming.incomplete = true;
        }
    }
}

#[derive(Default, Serialize)]
struct Counts {
    physical: u64,
    magical: u64,
    critical: u64,
    zero_delta: u64,
}

impl Counts {
    fn add(&mut self, hit: &Hit) {
        if hit.kind == "physical" {
            self.physical += 1;
        } else {
            self.magical += 1;
        }
        self.critical += u64::from(hit.critical);
        self.zero_delta += u64::from(hit.loss == 0.);
    }
}

#[derive(Default, Serialize)]
struct VitalBalance {
    instances: u64,
    above_all_nominal_hp: u64,
    below_all_nominal_hp: u64,
    minimum_excess: f64,
}

impl VitalBalance {
    fn compare(&mut self, incoming: &Incoming, lo: i32, hi: i32) {
        for damage in incoming.by_instance.values() {
            self.instances += 1;
            self.above_all_nominal_hp += u64::from(*damage > f64::from(hi));
            self.below_all_nominal_hp += u64::from(*damage < f64::from(lo));
            self.minimum_excess += (damage - f64::from(hi)).max(0.);
        }
    }
}

type Key = (String, &'static str, bool);

#[derive(Default)]
struct Bins(BTreeMap<u64, u64>);

impl Bins {
    fn add(&mut self, value: f64) {
        if value.is_finite() && value >= 0. && value < u64::MAX as f64 {
            *self.0.entry(value.round() as u64).or_default() += 1;
        }
    }

    fn mode(&self) -> Option<u64> {
        self.0
            .iter()
            .min_by_key(|(x, n)| (Reverse(**n), **x))
            .map(|(x, _)| *x)
    }

    fn score(&self, mode: Option<u64>) -> Value {
        let hits = self.0.values().sum::<u64>();
        let factor = mode.filter(|_| hits > 0);
        let same = factor.map(|f| self.0.get(&f).copied().unwrap_or(0));
        let error = factor.map(|f| {
            self.0
                .iter()
                .map(|(x, n)| x.abs_diff(f) as f64 * *n as f64)
                .sum::<f64>()
                / hits as f64
        });
        json!({"hits":hits,"same_bin":same,"mae":error})
    }
}

#[derive(Default)]
struct Hypotheses {
    battles: u64,
    targets: BTreeSet<String>,
    raw_factor: Bins,
    armor_factor: Bins,
    origin_power: Bins,
    defenses: BTreeSet<i32>,
}

impl Hypotheses {
    fn add(&mut self, hit: &Hit, plan: &Schedule) {
        self.targets.insert(hit.target.clone());
        if hit.origin <= 0. || hit.loss <= 0. {
            return;
        }
        self.raw_factor.add(10000. * hit.loss / hit.origin);
        if !hit.from_operator {
            return;
        }
        // 只接受所有难度候选都给出同一数值的属性。倍率与攻击力均为待检验的假设。
        let physical = hit.kind == "physical";
        let Some((lo, hi)) = plan.bounds(&hit.target, |e| if physical { e.defense } else { e.res })
        else {
            return;
        };
        if lo != hi {
            return;
        }
        self.defenses.insert(lo);
        if physical {
            let defense = f64::from(lo.max(0));
            let power = hit.origin + defense;
            if hit.origin > power * 0.05 {
                self.origin_power.add(100. * power);
                self.armor_factor.add(10000. * (hit.loss + defense) / power);
            }
        } else {
            let retained = (1. - f64::from(lo.clamp(0, 100)) / 100.).max(0.05);
            self.origin_power.add(100. * hit.origin / retained);
        }
    }

    fn score(&self, training: &Self) -> Value {
        json!({"battles":self.battles,"targets":self.targets.len(),"target_defense_or_res":self.defenses,
            "raw_factor_bps":self.raw_factor.score(training.raw_factor.mode()),
            "armor_factor_bps":self.armor_factor.score(training.armor_factor.mode()),
            "origin_power_cent":self.origin_power.score(training.origin_power.mode())})
    }
}

#[derive(Default, Serialize)]
pub(super) struct Study {
    operator_to_enemy: Counts,
    enemy_to_operator: Counts,
    excluded: u64,
    nominal_hp: VitalBalance,
    #[serde(skip)]
    classes: BTreeMap<Key, Hypotheses>,
}

impl Study {
    pub fn add(&mut self, plan: &Schedule, obs: &Observed) -> Value {
        self.excluded += obs.changes.excluded;
        let mut seen = BTreeSet::new();
        let mut by_direction = BTreeMap::<&str, Counts>::new();
        for hit in &obs.changes.hits {
            let (tag, total) = if hit.from_operator {
                ("operator_to_enemy", &mut self.operator_to_enemy)
            } else {
                ("enemy_to_operator", &mut self.enemy_to_operator)
            };
            total.add(hit);
            by_direction.entry(tag).or_default().add(hit);
            let key = (hit.source.clone(), hit.kind, hit.critical);
            let buckets = self.classes.entry(key.clone()).or_default();
            buckets.battles += u64::from(seen.insert(key));
            buckets.add(hit, plan);
        }
        let mut checked = BTreeMap::new();
        for (id, incoming) in &obs.changes.enemies {
            let targets = incoming.by_instance.len() as u64;
            // 退场事件没有实例号，只有整类敌人全部击杀且受击实例数吻合时才能核对。
            if incoming.incomplete
                || targets == 0
                || obs.nonstandard_finishes != 0
                || obs.spawned.get(id) != Some(&targets)
                || obs.killed.get(id) != Some(&targets)
                || obs.finished.get(id) != Some(&targets)
                || plan.bounds(id, |e| i32::from(e.regenerates)) != Some((0, 0))
            {
                continue;
            }
            let Some((lo, hi)) = plan.bounds(id, |e| e.hp) else {
                continue;
            };
            let mut balance = VitalBalance::default();
            balance.compare(incoming, lo, hi);
            self.nominal_hp.compare(incoming, lo, hi);
            checked.insert(id, json!({"hp_min":lo,"hp_max":hi,"observations":balance}));
        }
        json!({"direct":by_direction,"excluded":obs.changes.excluded,"nominal_hp":checked})
    }
}

pub(super) fn rules(training: &Study, holdout: &Study) -> Vec<Value> {
    let empty = Hypotheses::default();
    let keys: BTreeSet<_> = training
        .classes
        .keys()
        .chain(holdout.classes.keys())
        .collect();
    keys.into_iter()
        .map(|key| {
            let fit = training.classes.get(key).unwrap_or(&empty);
            let test = holdout.classes.get(key).unwrap_or(&empty);
            json!({"attacker":key.0,"damage_type":key.1,"critical":key.2,
            "raw_factor_bps":fit.raw_factor.mode(),"armor_factor_bps":fit.armor_factor.mode(),
            "origin_power_cent":fit.origin_power.mode(),
            "training":fit.score(fit),"holdout":test.score(fit)})
        })
        .collect()
}
