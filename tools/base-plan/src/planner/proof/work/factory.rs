use super::*;

pub(super) fn factory_is_current(state: &mut PlayerState, id: &str, start: i64) -> bool {
    state.get_i64(&["building", "rooms", "MANUFACTURE", id, "lastUpdateTime"])
        .is_some_and(|t| t >= start)
}

pub(super) fn factory_progress(state: &mut PlayerState, id: &str, start: i64) -> Option<i64> {
    if !factory_is_current(state, id, start) { return None; }
    let progress = state.get_f64(&["building", "rooms", "MANUFACTURE", id, "processPoint"])?;
    (0.0..=1e9).contains(&progress).then(|| (progress * SCALE as f64).ceil() as i64)
}

pub(super) fn retained_factory_rate(state: &mut PlayerState, id: &str) -> Option<i64> {
    let speed = state.get_f64(&["building", "rooms", "MANUFACTURE", id, "buff", "speed"])?;
    speed.is_finite().then(|| ((1.0 + speed.max(0.0)) * SCALE as f64).ceil() as i64)
}

fn unstaffed_factory(state: &mut PlayerState, team: &[i64]) -> bool {
    rules::manufacture::staffing_timeline_enabled(state) && team.iter().all(|&id| id <= 0)
}

// Invert an optimistic integer batch bound. The other stations and the
// same-product second phase are already granted their full capacity.
pub(super) fn minimum_opening_rate(
    batches: i64, elsewhere: i64, batch_work: i64, duration: i64, carry: i64, second: i64,
) -> Option<i64> {
    if batch_work <= 0 || duration <= 0 || elsewhere < 0 || carry < 0 || second < 0 { return None; }
    let room = i128::from(batches).saturating_sub(i128::from(elsewhere)).max(0);
    let need = room.checked_mul(i128::from(batch_work))?.checked_mul(i128::from(SCALE))?
        .saturating_sub(i128::from(carry) + i128::from(second) + i128::from(duration)).max(0);
    let duration = i128::from(duration);
    i64::try_from(need.checked_add(duration - 1)? / duration).ok()
}

pub(in super::super) fn filter_factory_pairs(paths: &[Option<Vec<i64>>], mut active: u32, station: usize, cap: i64) -> u32 {
    if paths.len() > u32::BITS as usize { return active; }
    for (i, rates) in paths.iter().enumerate() {
        if rates.as_ref().and_then(|row| row.get(station)).is_some_and(|need| cap < *need) {
            active &= !(1_u32 << i);
        }
    }
    active
}

/// 固定经验后，增加赤金不会降低可达的收益上界。
pub(super) fn first_potential_gold(mut hi: i64, wins: impl Fn(i64) -> bool) -> i64 {
    let mut lo = 0;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if wins(mid) { hi = mid; } else { lo = mid + 1; }
    }
    lo
}

pub(in super::super) struct ObservedFactoryCaps {
    pub(in super::super) viable: bool,
    pub(in super::super) terminal_masks: Option<u32>,
}

impl Work {
    pub(in super::super) fn observed_factory_caps(
        &self, state: &mut PlayerState, planned_mask: usize, start: i64, minimum: &[i64],
        possible_pairs: Option<&[Option<Vec<i64>>]>,
    ) -> ObservedFactoryCaps {
        let unknown = || ObservedFactoryCaps { viable: true, terminal_masks: None };
        if rules::accrue::building_clock(state) != Some(start) || minimum.len() != self.stations.len() {
            return unknown();
        }
        let observed_mask = self.stations.iter().enumerate().try_fold(0_usize, |mask, (i, station)| {
            let recipe = current_formula(state, &station.id)?;
            let gold = self.observed_recipe_types.get(&recipe)?;
            Some(mask | (usize::from(*gold) << i))
        });
        if observed_mask != Some(planned_mask) { return unknown(); }
        let caps = self.stations.iter().map(|station| self.observed_factory_peak(state, &station.id, start))
            .collect::<Vec<_>>();
        let fits = |rates: &[i64]| rates.len() != caps.len() ||
            rates.iter().zip(&caps).all(|(need, cap)| cap.is_none_or(|max| max >= *need));
        let terminal_masks = possible_pairs.filter(|pairs| pairs.len() <= u32::BITS as usize)
            .map(|pairs| pairs.iter().enumerate().fold(0_u32, |bits, (i, rates)| {
                bits | if rates.as_ref().is_some_and(|row| fits(row)) { 1_u32 << i } else { 0 }
            }));
        ObservedFactoryCaps { viable: fits(minimum) && terminal_masks != Some(0), terminal_masks }
    }

    pub(super) fn fresh_crew_peak(&self, team: &[i64]) -> Option<i64> {
        team.iter().copied().filter(|&id| id > 0).try_fold(self.speed.opening_team_base, |sum, id| {
            sum.checked_add(self.speed.opening_member_rates.get(&id).copied().flatten()?)
        })
    }

    pub(in super::super) fn partial_opening_crew_peak(
        &self, state: &mut PlayerState, id: &str, chosen: &[i64], left: usize, start: i64,
        unknown: &[i64], available: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        if left == 0 {
            return self.opening_crew_peak(state, id, chosen, start);
        }
        // Unknown profiles can occupy a future legal seat unless the
        // canonical prefix has physically used them already.
        if unknown.iter().copied().any(&available) { return None; }
        let survivors = self.ranked_opening_members.iter().copied().filter(|&(_, inst)| available(inst));
        let allowed_best = survivors.take(left).try_fold(self.fresh_crew_peak(chosen)?,
            |sum, (gain, _)| sum.checked_add(gain.max(0)))?;
        self.assignment_peak(state, id, allowed_best, start, None)
    }

    fn observed_factory_peak(&self, state: &mut PlayerState, id: &str, start: i64) -> Option<i64> {
        if !factory_is_current(state, id, start) { return None; }
        let team = room_ids(state, id);
        if unstaffed_factory(state, &team) { return Some(0); }
        let retained = retained_factory_rate(state, id)?;
        if retained > self.speed.single_rate { return None; }
        // At this point the old team has already left. Later projection
        // failures can only retain a value from this current team or this
        // observed opening, not some larger hypothetical earlier write.
        Some(retained.max(self.fresh_crew_peak(&team)?))
    }

    pub(in super::super) fn factory_index(&self, id: &str) -> Option<usize> {
        self.stations.iter().position(|room| room.id == id)
    }

    pub(in super::super) fn opening_crew_peak(
        &self, state: &mut PlayerState, id: &str, chosen: &[i64], start: i64,
    ) -> Option<i64> {
        if unstaffed_factory(state, chosen) {
            return factory_is_current(state, id, start).then_some(0);
        }
        self.assignment_peak(state, id, self.fresh_crew_peak(chosen)?, start, None)
    }

    pub(in super::super) fn crew_peak_with_fixed_control(
        &self, state: &mut PlayerState, id: &str, chosen: &[i64], start: i64, bounded_base: i64,
    ) -> Option<i64> {
        // 空班组可能使刷新失败，固定中控时仍须覆盖旧速度。
        self.assignment_peak(state, id, self.fresh_crew_peak(chosen)?, start, Some(bounded_base))
    }

    fn assignment_peak(
        &self, state: &mut PlayerState, id: &str, chosen_peak: i64, start: i64, fixed_base: Option<i64>,
    ) -> Option<i64> {
        if !factory_is_current(state, id, start) { return None; }
        let retained = retained_factory_rate(state, id)?;
        let initial = self.fresh_crew_peak(&room_ids(state, id))?;
        // 同时刻其他房间的排班只会减员，固定中控仅影响重算的新旧班组峰值。
        let projected = |rate: i64| match fixed_base {
            Some(base) => rate.checked_sub(self.speed.opening_team_base)?.checked_add(base),
            None => Some(rate),
        };
        Some(retained.max(projected(chosen_peak)?).max(projected(initial)?).min(self.speed.single_rate))
    }

    /// Necessary rate for each first roster if the target requires almost
    /// every producible bar. Prior ready output is accounted by Envelope.
    pub(in super::super) fn gold_opening_min_rate(
        &self, model: &Model<'_>, state: &mut PlayerState, shifts: &[Shift], required: i64,
    ) -> Option<(i64, i64, super::super::gold_requirement::GoldBatchNeed)> {
        let [first, second] = shifts else { return None; };
        if required <= 0 || !first.can_plan() || !second.can_plan() || !first.visit_at_end
            || !second.visit_at_end || first.end != second.start || self.stations.len() != 3
            || self.gold.output != 1 || rules::accrue::building_clock(state) != Some(first.start)
        {
            return None;
        }
        let (d0, d1) = (first.end.checked_sub(first.start)?, second.end.checked_sub(second.start)?);
        if d0 <= 0 || d1 <= 0 { return None; }
        let unit = i128::from(self.gold.points) * i128::from(SCALE);
        let second_rate = i128::from(self.speed.single_rate.checked_add(1)?);
        let mut capacity = Vec::with_capacity(3);
        for station in &self.stations {
            if !station.gold { return None; }
            let progress = factory_progress(state, &station.id, first.start)?;
            let current = current_formula(state, &station.id)?;
            let room = model.rooms.iter().find(|r| r.id == station.id)?;
            if !std::iter::once(&current).chain(&room.production.options).chain(&room.production.mandatory)
                .all(|id| model.formulas.get(id).is_some_and(|f| {
                    f.item_id == GOLD_BAR || model.exp_items.contains_key(&f.item_id)
                }))
            {
                return None;
            }
            let credit = if model.formulas.get(&current)?.item_id == GOLD_BAR {
                i128::from(progress)
            } else { 0 };
            let both = (i128::from(d0.checked_add(d1)?) * second_rate + credit) / unit;
            let either = (i128::from(d0.max(d1)) * second_rate + credit) / unit;
            capacity.push((both, either, credit));
        }
        let total: i128 = capacity.iter().map(|&(both, _, _)| both).sum();
        let required = i128::from(required);
        if required > total { return None; }
        let mut minimum = i64::MAX;
        let mut min_rate = [0; 3];
        let mut first_credit = [0; 3];
        for (idx, (both, either, credit)) in capacity.into_iter().enumerate() {
            let necessary = required - (total - both);
            // If just one Gold period suffices here, there is no proof
            // that the final opening crew runs this product.
            if necessary <= either { return None; }
            let missing = necessary * unit - credit - i128::from(d1) * second_rate - i128::from(d0);
            if missing <= 0 { return None; }
            let rate = (missing + i128::from(d0) - 1) / i128::from(d0);
            let rate = i64::try_from(rate).ok()?;
            minimum = minimum.min(rate);
            min_rate[idx] = rate;
            first_credit[idx] = credit;
        }
        let second_room_work = i128::from(d1) * second_rate;
        let second_total_rate = self.speed.gold_rates.get(3)?.checked_add(3)?;
        if second_total_rate <= 0 { return None; }
        let interval = super::super::gold_requirement::GoldBatchNeed {
            rooms: std::array::from_fn(|i| self.stations[i].id.clone()),
            min_rate, credit: first_credit, bars: i64::try_from(required).ok()?, first_seconds: d0, unit,
            second_room_work, second_layout_work: (i128::from(d1) * i128::from(second_total_rate)).min(3 * second_room_work),
        };
        // 各站无法保证同时达到峰值。将逐站上限与计入已有进度的联合工时上限取交集。
        let peak_gold = self.speed.gold_rates.iter().take(4).copied().max()?.checked_add(3)?;
        let joint_work = i128::from(d0.checked_add(d1)?).checked_mul(i128::from(peak_gold))?
            .checked_add(first_credit.into_iter().sum())?;
        Some((minimum, i64::try_from(total.min(joint_work / unit)).ok()?, interval))
    }

    // 每班每站只用一种配方。给定作战记录批数，保留最多能同时生产的赤金批数。
    // 总工时界仍会在合并后约束实际批数，因此每站也允许少生产一些记录。
    pub(super) fn station_frontier(
        &self,
        openings: &[StationOpening<'_>],
        shifts: &[Shift],
    ) -> Option<Vec<i64>> {
        let last = shifts.iter().rposition(|s| s.visit_at_end)?;
        if last >= 168 || openings.iter().any(|opening| opening.lag > 0) {
            return None;
        }
        let mut frontier = vec![0_i64];
        for opening in openings {
            let station = opening.station;
            // dp[i][n] 是前 i 班产出 n 批记录时最多的赤金批数。枚举最后一段
            // 连续生产的起点，同配方连续段可合并，只有开场延续原配方才能带入进度。
            let mut dp = vec![vec![0_i64]];
            for end in 0..=last {
                let mut row = Vec::new();
                for (first, prev) in dp.iter().enumerate() {
                    let elapsed = shifts[end].end - shifts[first].start;
                    let points = elapsed.checked_mul(self.speed.single_rate.checked_add(1)?)?;
                    let count = |keep: bool, batch: Batch| {
                        (points + if first == 0 && keep { opening.progress } else { 0 })
                            / SCALE
                            / batch.points
                    };
                    let gold = if station.gold {
                        count(opening.gold, self.gold)
                    } else {
                        0
                    };
                    let n = if station.experience {
                        count(opening.experience, self.experience) as usize
                    } else {
                        0
                    };
                    if prev.len() + n > 1025 {
                        return None;
                    }
                    if row.len() < prev.len() + n {
                        row.resize(prev.len() + n, -1);
                    }
                    for (i, &bars) in prev.iter().enumerate() {
                        if bars < 0 {
                            continue;
                        }
                        if station.gold {
                            row[i] = row[i].max(bars + gold);
                        }
                        if station.experience {
                            row[i + n] = row[i + n].max(bars);
                        }
                    }
                }
                dp.push(row);
            }
            let mut local = dp.pop()?;
            if local.iter().all(|&bars| bars < 0) {
                return None;
            }
            for i in (1..local.len()).rev() {
                local[i - 1] = local[i - 1].max(local[i]);
            }
            let mut merged = vec![0; frontier.len() + local.len() - 1];
            for (i, &a) in frontier.iter().enumerate() {
                for (j, &b) in local.iter().enumerate() {
                    merged[i + j] = merged[i + j].max(a + b);
                }
            }
            frontier = merged;
        }
        Some(frontier)
    }
}
