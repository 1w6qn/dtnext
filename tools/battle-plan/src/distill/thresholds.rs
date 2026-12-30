use super::{Observed, Sample, Schedule, Spawns, projection::Controls, record::SampleResult};
use crate::stage::Enemy;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn unsupported_enemy(enemy: &Enemy) -> Option<&'static str> {
    if enemy.hp <= 0 {
        Some("missing_initial_hp")
    } else if enemy.regeneration != 0. {
        Some("passive_hp_change")
    } else if enemy.abilities.revive.is_some() {
        Some("enemy_revives")
    } else if enemy.immortal || enemy.immune_damage || enemy.one_per_hit || enemy.spawning.is_some()
    {
        Some("special_health_or_spawn_rule")
    } else if enemy.not_count || enemy.neutral.is_some() {
        Some("nonstandard_enemy")
    } else {
        None
    }
}

struct Loss {
    enemy: String,
    before: f64,
    total: f64,
    last_seq: u64,
}

#[derive(Default)]
pub(super) struct Capture {
    gap: Option<&'static str>,
    losses: BTreeMap<u64, Loss>,
}

impl Capture {
    pub(super) fn reject(&mut self, reason: &'static str) {
        self.gap.get_or_insert(reason);
    }

    pub(super) fn loss(&mut self, enemy: &str, instance: u64, seq: u64, amount: f64) {
        if self.gap.is_some() {
            return;
        }
        let hit = self.losses.entry(instance).or_insert_with(|| Loss {
            enemy: enemy.to_owned(),
            before: 0.,
            total: 0.,
            last_seq: 0,
        });
        if hit.enemy != enemy {
            self.reject("instance_reused_by_another_enemy");
            return;
        }
        hit.before = hit.total;
        hit.total += amount;
        hit.last_seq = seq;
        if !hit.total.is_finite() {
            self.reject("nonfinite_loss");
        }
    }

    fn check(&self, schedule: &Schedule, obs: &Observed) -> SampleResult<()> {
        if schedule.random
            || schedule.order.is_none()
            || schedule.slots.is_none()
            || !schedule.schedule_warnings.is_empty()
        {
            return Err("unresolved_or_variable_schedule");
        }
        if obs.leaks != 0 || obs.other_finishes != 0 || obs.nonstandard_finishes != 0 {
            return Err("leaks_or_special_exits");
        }
        if obs.spawned.is_empty()
            || obs.spawned != schedule.expected
            || obs.spawned != obs.killed
            || obs.kills != obs.spawn_order.len() as u64
        {
            return Err("incomplete_spawn_or_kill_counts");
        }
        if let Some(reason) = self.gap {
            return Err(reason);
        }
        let mut counts = Spawns::new();
        for hit in self.losses.values() {
            *counts.entry(hit.enemy.clone()).or_default() += 1;
        }
        if counts != obs.spawned {
            return Err("damaged_instances_do_not_cover_spawns");
        }
        // 必须能检查全部候选，不能先丢弃缺少证据的候选再得出唯一吻合。
        for (_, enemies) in schedule.candidate_enemies() {
            for id in counts.keys() {
                let stats = enemies.get(id).ok_or("missing_enemy_profile")?;
                if let Some(reason) = stats.threshold_gap {
                    return Err(reason);
                }
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Conflict<'a> {
    last_loss_seq: u64,
    enemy: &'a str,
    hp: i32,
    before: f64,
    total: f64,
}

#[derive(Default, Serialize)]
struct Score<'a> {
    matching_instances: usize,
    reached_before_last: usize,
    below_after_last: usize,
    hp_by_enemy: BTreeMap<&'a str, i32>,
    first_conflict: Option<Conflict<'a>>,
}

impl<'a> Score<'a> {
    fn observe(&mut self, loss: &'a Loss, hp: i32) {
        self.hp_by_enemy.insert(&loss.enemy, hp);
        if loss.before >= f64::from(hp) {
            self.reached_before_last += 1;
        } else if loss.total < f64::from(hp) {
            self.below_after_last += 1;
        } else {
            self.matching_instances += 1;
            return;
        }
        if self
            .first_conflict
            .as_ref()
            .is_none_or(|previous| loss.last_seq < previous.last_loss_seq)
        {
            self.first_conflict = Some(Conflict {
                last_loss_seq: loss.last_seq,
                enemy: &loss.enemy,
                hp,
                before: loss.before,
                total: loss.total,
            });
        }
    }
}

#[derive(Default, Serialize)]
struct Summary {
    observations: usize,
    excluded: BTreeMap<&'static str, usize>,
    unique_candidate: BTreeMap<String, usize>,
    ambiguous: usize,
    no_match: usize,
}

impl Summary {
    fn record<'a>(
        &mut self,
        schedule: &'a Schedule,
        obs: &Observed,
        capture: &Capture,
        detailed: bool,
    ) -> (Value, Option<&'a str>) {
        self.observations += 1;
        if let Err(reason) = capture.check(schedule, obs) {
            *self.excluded.entry(reason).or_default() += 1;
            return (json!({"status":"excluded","reason":reason}), None);
        }
        let mut scores = BTreeMap::new();
        let mut matches = Vec::new();
        for (stage, enemies) in schedule.candidate_enemies() {
            let mut score = Score::default();
            for loss in capture.losses.values() {
                score.observe(loss, enemies[&loss.enemy].hp);
            }
            if score.matching_instances == capture.losses.len() {
                matches.push(stage);
            }
            scores.insert(stage, score);
        }
        let (status, unique) = match matches.as_slice() {
            [] => {
                self.no_match += 1;
                ("no_match", None)
            }
            &[stage] => {
                *self.unique_candidate.entry(stage.to_owned()).or_default() += 1;
                ("unique_candidate", Some(stage))
            }
            _ => {
                self.ambiguous += 1;
                ("ambiguous", None)
            }
        };
        let mut report = json!({"status":status,"matching_candidates":matches,
            "instances":capture.losses.len(),"resource_version_recorded":obs.version_recorded});
        if detailed {
            report["scores"] = json!(scores);
        }
        (report, unique)
    }
}

#[derive(Default, Serialize)]
pub(super) struct Study {
    primary: Summary,
    paired_next_battle: Summary,
    same_unique_candidate: usize,
    conflicting_unique_candidates: usize,
}

impl Study {
    pub(super) fn add(
        &mut self,
        schedule: &Schedule,
        obs: &Observed,
        sample: &Sample,
        controls: &Controls,
        unique: bool,
    ) -> Option<Value> {
        if schedule.candidates.len() < 2 {
            return None;
        }
        let (mut report, primary) = self
            .primary
            .record(schedule, obs, &sample.hp_threshold, true);
        if unique && let Some((other, capture)) = controls.paired_thresholds(sample, obs) {
            let (paired, secondary) = self
                .paired_next_battle
                .record(schedule, other, capture, false);
            report["paired_next_battle"] = paired;
            if let (Some(a), Some(b)) = (primary, secondary) {
                self.same_unique_candidate += usize::from(a == b);
                self.conflicting_unique_candidates += usize::from(a != b);
                report["same_unique_candidate"] = Value::Bool(a == b);
            }
        }
        Some(report)
    }
}
