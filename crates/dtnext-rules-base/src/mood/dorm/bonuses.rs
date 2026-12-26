use std::collections::{BTreeMap, HashMap, HashSet};

use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::prelude::*;

use super::{
    count_entities, dorm_resource_point_rate, lock_dorm_single_target, split_dorm_buffs,
    sum_by_group_max, DormBuffEntry, DormCensus, DormConditionKind, DormConditional,
    DormIndividualEntry, DormIndividualTarget, DormInfo, DormTeamRate, DORM_ALL_TEAM_GROUP,
    DORM_LOCK_ENABLED, DORM_MEASURE_SCOPE, DORM_SCOPE_FIX, DORM_SELF_COUNT_FIX,
    DORM_SINGLE_TEAM_GROUP,
};
use crate::building_skills::{buff_group_key, ActiveBuff};
use crate::mood::{read_building_ap, MAX_AP};
use crate::room::RoomSlot;
use crate::skill_text::character_name;

pub(in super::super) fn dorm_bonuses(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    census: DormCensus<'_>,
    resource_pool: &HashMap<String, i64>,
    extra_recruit_slots: i64,
) -> RuleResult<BTreeMap<String, DormInfo>> {
    let slots = census.slots;
    let mut recovery = DormRecovery {
        package,
        census,
        resource_pool,
        extra_recruit_slots,
        lock_single: crate::ext::ext_get_i64(state, DORM_LOCK_ENABLED).is_some_and(|at| now >= at),
        scope_fix: DORM_SCOPE_FIX.enabled_at(state).is_some_and(|at| now >= at),
        measure_scope: DORM_MEASURE_SCOPE
            .enabled_at(state)
            .is_some_and(|at| now >= at),
        self_count_fix: DORM_SELF_COUNT_FIX
            .enabled_at(state)
            .is_some_and(|at| now >= at),
    };
    let mut dorms = BTreeMap::new();
    for room in slots {
        if room.room_type == "DORMITORY" {
            let bonuses = recovery.room_bonuses(state, room)?;
            dorms.insert(room.slot_id.clone(), bonuses);
        }
    }
    Ok(dorms)
}

struct DormRecovery<'a> {
    package: &'a Package,
    census: DormCensus<'a>,
    resource_pool: &'a HashMap<String, i64>,
    extra_recruit_slots: i64,
    lock_single: bool,
    scope_fix: bool,
    measure_scope: bool,
    self_count_fix: bool,
}

#[derive(Default)]
struct RoomEffects {
    all: Vec<DormBuffEntry>,
    single: Vec<DormBuffEntry>,
    all_team_rates: Vec<DormTeamRate>,
    single_team_rates: Vec<DormTeamRate>,
    shared: Vec<DormBuffEntry>,
    self_of: HashMap<i64, f64>,
    exclude_other: HashSet<i64>,
    conditionals: Vec<DormConditional>,
    individuals: Vec<(i64, DormIndividualEntry)>,
    single_owners: Vec<i64>,
    aps: Vec<(i64, f64)>,
}

impl DormRecovery<'_> {
    fn room_bonuses(&mut self, state: &mut PlayerState, room: &RoomSlot) -> RuleResult<DormInfo> {
        let mut effects = self.collect_effects(state, room);
        let (by_group, unfull) = self.room_groups(&effects, room.level);
        let all_bonus: f64 = by_group
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum();
        let team_bonus_of = self.team_bonuses(room, &effects.all_team_rates, &by_group);
        let all_bonus = all_bonus + self.resource_bonus(room);
        let individual_bonus_of = self.individual_bonuses(room, &effects.individuals, &by_group);
        let shared_total = sum_by_group_max(&effects.shared);
        let single_target = effects.single_target(state, &room.slot_id, self.lock_single)?;
        let single_bonus = self.single_bonus(&mut effects, single_target);
        let shared_per = if unfull > 0.0 {
            shared_total / unfull
        } else {
            0.0
        };

        Ok(DormInfo {
            all_bonus,
            team_bonus_of,
            individual_bonus_of,
            single_bonus,
            single_target,
            shared_per,
            self_of: effects.self_of,
            exclude_other: effects.exclude_other,
            conditionals: effects.conditionals,
        })
    }

    fn collect_effects(&self, state: &mut PlayerState, room: &RoomSlot) -> RoomEffects {
        let mut effects = RoomEffects::default();
        for &inst in &room.members {
            let ap = read_building_ap(state, &inst.to_string()).unwrap_or(MAX_AP as f64);
            effects.aps.push((inst, ap));
            let Some(buffs) = self.census.active.get(&inst) else {
                continue;
            };
            let split = split_dorm_buffs(
                buffs,
                self.scope_fix.then_some(self.package),
                self.measure_scope,
                self.self_count_fix,
            );
            if !split.exclude_self.is_empty() {
                effects
                    .self_of
                    .insert(inst, sum_by_group_max(&split.exclude_self));
                effects.exclude_other.insert(inst);
                continue;
            }
            effects.all.extend(split.all);
            effects.shared.extend(split.shared);
            effects.conditionals.extend(split.conditionals);
            effects
                .individuals
                .extend(split.individuals.into_iter().map(|entry| (inst, entry)));
            if !split.single.is_empty() {
                effects.single.extend(split.single);
                effects.single_owners.push(inst);
            }
            // 没有基建时钟时只采用描述里的第一个数值。
            if self.census.highest_per_slot {
                self.collect_team_rates(&mut effects, buffs);
            }
            let self_sum = sum_by_group_max(&split.self_only)
                + if self.self_count_fix {
                    sum_by_group_max(&split.self_per_other)
                        * room.members.len().saturating_sub(1) as f64
                } else {
                    0.0
                };
            if self_sum != 0.0 {
                effects.self_of.insert(inst, self_sum);
            }
        }
        effects
    }

    fn collect_team_rates(&self, effects: &mut RoomEffects, buffs: &[ActiveBuff]) {
        for buff in buffs {
            let (rates, group) = match buff_group_key(&buff.buff_id) {
                DORM_ALL_TEAM_GROUP => (&mut effects.all_team_rates, DORM_ALL_TEAM_GROUP),
                DORM_SINGLE_TEAM_GROUP => (&mut effects.single_team_rates, DORM_SINGLE_TEAM_GROUP),
                "dorm_rec_single_P" if self.lock_single => {
                    (&mut effects.single_team_rates, "dorm_rec_single_P")
                }
                "dorm_rec_single_power" if self.lock_single => {
                    (&mut effects.single_team_rates, "dorm_rec_single_power")
                }
                _ => continue,
            };
            if let Some(rate) = DormTeamRate::parse(group, &buff.description, self.package) {
                rates.push(rate);
            }
        }
    }

    // 固定技能与条件技能同组时，按折算后的总值取最高。
    fn room_groups(&mut self, effects: &RoomEffects, level: i64) -> (BTreeMap<String, f64>, f64) {
        let mut best = BTreeMap::new();
        let mut include = |group: &str, value: f64| {
            let current = best.entry(group.to_owned()).or_insert(f64::MIN);
            if value > *current {
                *current = value;
            }
        };
        for entry in &effects.all {
            include(&entry.group, entry.value);
        }
        let unfull = effects
            .aps
            .iter()
            .filter(|(_, ap)| *ap < MAX_AP as f64)
            .count() as f64;
        for cond in &effects.conditionals {
            include(
                &cond.group,
                cond.base + self.uniform_bonus(cond, level, unfull),
            );
        }
        (best, unfull)
    }

    fn uniform_bonus(&mut self, cond: &DormConditional, level: i64, unfull: f64) -> f64 {
        let census = &mut self.census;
        match &cond.kind {
            DormConditionKind::MoodAtMost { .. } => 0.0,
            DormConditionKind::PerLevel { per } => *per * level as f64,
            DormConditionKind::PerUnfull { per } => *per * unfull,
            DormConditionKind::RoomCount { room, per } => {
                *per * census.room_counts.get(room).copied().unwrap_or(0) as f64
            }
            DormConditionKind::RecruitSlots { per } => {
                *per * self.extra_recruit_slots.max(0) as f64
            }
            DormConditionKind::EntityCount { keyword, per, cap } => {
                let count = match census.entity_counts.get(keyword) {
                    Some(count) => *count,
                    None => {
                        let count = count_entities(
                            &census.stationed,
                            keyword,
                            self.package,
                            &mut census.meta_cache,
                        );
                        census.entity_counts.insert(keyword.clone(), count);
                        count
                    }
                };
                let count = match cap {
                    Some(cap) => count.min(*cap),
                    None => count,
                };
                *per * count as f64
            }
        }
    }

    fn character(&self, inst: i64) -> Option<Record<'_>> {
        let id = self.census.char_ids.get(&inst)?;
        self.package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
    }

    fn team_bonuses(
        &self,
        room: &RoomSlot,
        rates: &[DormTeamRate],
        by_group: &BTreeMap<String, f64>,
    ) -> HashMap<i64, f64> {
        let mut bonuses = HashMap::new();
        let Some(&base) = by_group
            .get(DORM_ALL_TEAM_GROUP)
            .filter(|_| !rates.is_empty())
        else {
            return bonuses;
        };
        for &inst in &room.members {
            let boosted = self.character(inst).and_then(|character| {
                rates
                    .iter()
                    .filter(|rate| rate.matches(character))
                    .map(|rate| rate.boosted)
                    .reduce(f64::max)
            });
            if let Some(boosted) = boosted.filter(|&boosted| boosted > base) {
                // 房间已计入同族基础档，只给目标补足到它的最高档。
                bonuses.insert(inst, boosted - base);
            }
        }
        bonuses
    }

    fn resource_bonus(&self, room: &RoomSlot) -> f64 {
        let mut extra = 0.0_f64;
        for inst in &room.members {
            let Some(buffs) = self.census.active.get(inst) else {
                continue;
            };
            for buff in buffs {
                if let Some(rate) = dorm_resource_point_rate(&buff.description, self.resource_pool)
                {
                    extra = extra.max(rate);
                }
            }
        }
        extra
    }

    fn individual_bonuses(
        &self,
        room: &RoomSlot,
        entries: &[(i64, DormIndividualEntry)],
        by_group: &BTreeMap<String, f64>,
    ) -> HashMap<i64, f64> {
        let mut bonuses = HashMap::new();
        if entries.is_empty() {
            return bonuses;
        }
        for target in &room.members {
            let target_name = self
                .census
                .char_ids
                .get(target)
                .and_then(|id| character_name(self.package, id));
            let mut best = BTreeMap::<&str, f64>::new();
            for (owner, entry) in entries {
                let applies = match &entry.target {
                    DormIndividualTarget::EveryoneExceptOwner => owner != target,
                    DormIndividualTarget::Named(names) => target_name
                        .is_some_and(|name| names.iter().any(|candidate| candidate == name)),
                };
                if applies {
                    let value = best.entry(entry.group.as_str()).or_insert(entry.value);
                    *value = value.max(entry.value);
                }
            }
            // 全员档已计入房间基值，同族定向档只补比基值高的部分。
            let bonus = best
                .into_iter()
                .map(|(group, value)| {
                    (value - by_group.get(group).copied().unwrap_or_default()).max(0.0)
                })
                .sum::<f64>();
            if bonus != 0.0 {
                bonuses.insert(*target, bonus);
            }
        }
        bonuses
    }

    fn single_bonus(&self, effects: &mut RoomEffects, target: Option<i64>) -> f64 {
        if let Some(character) = target
            .filter(|_| !effects.single_team_rates.is_empty())
            .and_then(|inst| self.character(inst))
        {
            effects.single.extend(
                effects
                    .single_team_rates
                    .iter()
                    .filter(|rate| rate.matches(character))
                    .map(|rate| DormBuffEntry {
                        group: rate.group.to_string(),
                        value: rate.boosted,
                    }),
            );
        }
        if self.lock_single {
            target.map_or(0.0, |_| {
                effects
                    .single
                    .iter()
                    .map(|entry| entry.value)
                    .fold(0.0, f64::max)
            })
        } else {
            sum_by_group_max(&effects.single)
        }
    }
}

impl RoomEffects {
    fn single_target(
        &self,
        state: &mut PlayerState,
        slot: &str,
        lock_single: bool,
    ) -> RuleResult<Option<i64>> {
        let mut target = None;
        let mut lowest_ap = f64::INFINITY;
        for &(inst, ap) in &self.aps {
            if self.single_owners.contains(&inst)
                || ap >= MAX_AP as f64
                || (lock_single && self.exclude_other.contains(&inst))
            {
                continue;
            }
            if ap < lowest_ap {
                lowest_ap = ap;
                target = Some(inst);
            }
        }
        if !lock_single {
            return Ok(target);
        }
        lock_dorm_single_target(
            state,
            slot,
            &self.single_owners,
            |inst| {
                !self.single_owners.contains(&inst)
                    && !self.exclude_other.contains(&inst)
                    && self
                        .aps
                        .iter()
                        .any(|&(id, ap)| id == inst && ap < MAX_AP as f64)
            },
            target,
        )
    }
}
