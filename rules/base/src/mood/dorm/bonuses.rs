use std::collections::{BTreeMap, HashMap, HashSet};

use dtnext_rules_core::prelude::*;

use super::{
    count_entities, dorm_resource_point_rate, lock_dorm_single_target, split_dorm_buffs,
    sum_by_group_max, DormBuffEntry, DormCensus, DormConditionKind, DormConditional,
    DormIndividualEntry, DormIndividualTarget, DormInfo, DormTeamRate, DORM_ALL_TEAM_GROUP,
    DORM_LOCK_ENABLED, DORM_MEASURE_SCOPE, DORM_SCOPE_FIX, DORM_SELF_COUNT_FIX,
    DORM_SINGLE_TEAM_GROUP,
};
use crate::skills::{buff_group_key, ActiveBuff, Operator};
use crate::mood::{parse_vup_values, read_building_ap, MAX_AP, MOOD_AP_PER_POINT};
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
        let mut unfull: Vec<_> = effects.aps.iter()
            .filter(|(_, ap)| *ap < MAX_AP as f64)
            .map(|(inst, _)| *inst)
            .collect();
        let all_bonus = self.room_bonus(&effects, room.level, unfull.len() as f64);
        let shared = sum_by_group_max(&effects.shared);
        let mut single_target = effects.single_target(
            state, &room.slot_id, self.lock_single, effects.aps.len(),
        )?;
        let mut single_bonus = self.single_bonus(&mut effects, single_target);
        let mut shared_per = 0.0;
        // 小酌怡情只有一人受益时与单体恢复比较，多人时与各自的群体恢复比较。
        if shared > 0.0 {
            // 「自律」计入宿舍未满人数，但不能成为其他来源的恢复目标。
            unfull.retain(|inst| !effects.exclude_other.contains(inst));
            match unfull.as_slice() {
                [] => {}
                [inst] => {
                    single_target = Some(*inst);
                    single_bonus = single_bonus.max(shared);
                }
                members => shared_per = shared / members.len() as f64,
            }
        }
        let individual_bonus_of = self.individual_bonuses(&effects, all_bonus, shared_per);

        Ok(DormInfo {
            all_bonus,
            individual_bonus_of,
            single_bonus,
            single_target,
            self_of: effects.self_of,
            exclude_other: effects.exclude_other,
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
            let mut split = split_dorm_buffs(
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
            for entry in &mut split.all {
                if entry.group == "dorm_rec_all&bd" {
                    let extra = buffs.iter()
                        .filter(|buff| buff_group_key(&buff.buff_id) == entry.group)
                        .filter_map(|buff| dorm_resource_point_rate(&buff.description, self.resource_pool))
                        .fold(0.0, f64::max);
                    entry.value += extra;
                }
            }
            // 净化呼吸与同一名干员的沉静心灵分属两个技能槽。
            for condition in &mut split.conditionals {
                if matches!(condition.kind, DormConditionKind::MoodAtMost { .. }) && condition.base == 0.0 {
                    condition.base = split.all.iter().map(|entry| entry.value).fold(0.0, f64::max);
                }
            }
            effects.all.extend(split.all);
            effects.shared.extend(split.shared);
            effects.conditionals.extend(split.conditionals);
            for mut entry in split.individuals {
                if let DormIndividualTarget::Named { partner, .. } = &entry.target {
                    let Some(base) = self.partner_recovery(room, partner) else { continue };
                    entry.value += base;
                }
                effects.individuals.push((inst, entry));
            }
            if !split.single.is_empty() {
                effects.single.extend(split.single);
                effects.single_owners.push(inst);
            }
            // 没有基建时钟时只采用描述里的第一个数值。
            if self.census.elapsed_clock_active {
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

    // 宿舍群体恢复按加成后的最终值取最高，不按技能编号分组叠加。
    fn room_bonus(&mut self, effects: &RoomEffects, level: i64, unfull: f64) -> f64 {
        let mut best = effects.all.iter().map(|entry| entry.value).fold(0.0, f64::max);
        for cond in &effects.conditionals {
            best = best.max(cond.base + self.uniform_bonus(cond, level, unfull));
        }
        best
    }

    fn uniform_bonus(&mut self, cond: &DormConditional, level: i64, unfull: f64) -> f64 {
        let census = &mut self.census;
        match &cond.kind {
            DormConditionKind::MoodAtMost { .. } => 0.0,
            DormConditionKind::PerLevel { per } => *per * level as f64,
            DormConditionKind::PerUnfull { per } => *per * unfull,
            DormConditionKind::RoomCount { room, per } => {
                let count = if *room == "POWER" {
                    crate::room::speed::power_room_count(
                        census.slots, census.active, census.char_ids, self.package,
                    )
                } else {
                    census.slots.iter().filter(|slot| slot.room_type == *room).count() as i64
                };
                *per * count as f64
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
        self.package.character(id)
    }

    fn partner_recovery(&self, room: &RoomSlot, name: &str) -> Option<f64> {
        let partner = room.members.iter().find(|inst| {
            self.census.char_ids.get(*inst)
                .and_then(|id| character_name(self.package, id)) == Some(name)
        })?;
        self.census.active.get(partner)?.iter()
            .filter(|buff| buff.family().is("dorm_rec_all"))
            .filter_map(|buff| parse_vup_values(&buff.description).first().copied())
            .reduce(f64::max)
    }

    fn individual_bonuses(
        &self,
        effects: &RoomEffects,
        all_bonus: f64,
        shared_per: f64,
    ) -> HashMap<i64, f64> {
        let mut bonuses = HashMap::new();
        for &(target, ap) in &effects.aps {
            let mut best = all_bonus;
            if ap < MAX_AP as f64 {
                best = best.max(shared_per);
            }
            for cond in &effects.conditionals {
                if let DormConditionKind::MoodAtMost { threshold_points, extra } = &cond.kind {
                    if ap <= (threshold_points * MOOD_AP_PER_POINT) as f64 {
                        best = best.max(cond.base + extra);
                    }
                }
            }
            if !effects.all_team_rates.is_empty() || !effects.individuals.is_empty() {
                let Some(character) = self.character(target) else { continue };
                for rate in &effects.all_team_rates {
                    if rate.matches(character) {
                        best = best.max(rate.boosted);
                    }
                }
                for (owner, entry) in &effects.individuals {
                    let applies = match &entry.target {
                        DormIndividualTarget::EveryoneExceptOwner => *owner != target,
                        DormIndividualTarget::Named { names, .. } => character.str("Name")
                            .is_some_and(|name| names.iter().any(|candidate| candidate == name)),
                    };
                    if applies {
                        best = best.max(entry.value);
                    }
                }
            }
            if best > all_bonus {
                bonuses.insert(target, best - all_bonus);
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

pub(crate) fn lock_dorm_on_entry(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    order: &[i64],
    retained: usize,
) -> RuleResult {
    if !super::dorm_lock_enabled(state) {
        return Ok(());
    }
    let measure_scope = DORM_MEASURE_SCOPE.enabled(state);
    let mut effects = RoomEffects::default();
    for &inst in order {
        let key = inst.to_string();
        let Some(operator) = Operator::read(state, &key) else { continue };
        let buffs = operator.buffs(package, "DORMITORY", false);
        let split = split_dorm_buffs(&buffs, Some(package), measure_scope, false);
        if !split.exclude_self.is_empty() {
            effects.exclude_other.insert(inst);
        } else if !split.single.is_empty() {
            effects.single_owners.push(inst);
        }
        let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
        effects.aps.push((inst, ap));
    }
    effects.single_target(state, slot, true, retained)?;
    Ok(())
}

impl RoomEffects {
    fn single_target(
        &self,
        state: &mut PlayerState,
        slot: &str,
        lock_single: bool,
        present: usize,
    ) -> RuleResult<Option<i64>> {
        // 首名持有者进驻时，先从当时在场的人中选最低心情。若无人可选，锁定之后首位符合者。
        let initial = self.aps.iter()
            .position(|(inst, _)| self.single_owners.contains(inst))
            .map_or(present, |index| present.max(index + 1));
        let mut target = None;
        let mut lowest_ap = f64::INFINITY;
        for (index, &(inst, ap)) in self.aps.iter().enumerate() {
            if index >= initial && target.is_some() {
                break;
            }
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
