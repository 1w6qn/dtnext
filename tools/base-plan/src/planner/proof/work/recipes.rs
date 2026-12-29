use super::factory::{
    factory_progress, first_potential_gold, minimum_opening_rate, retained_factory_rate,
};
use super::*;

fn ceil_batches(output: i64, batch: Batch) -> Option<i64> {
    if output <= 0 { return Some(0); }
    if batch.output <= 0 { return None; }
    Some(output / batch.output + i64::from(output % batch.output != 0))
}

/// 被支配的产量组合在追加任意班次后仍被支配。
pub(super) fn product_work(
    speed: &rules::room::speed::ManufactureSpeedCeiling,
    shifts: &[Shift],
    rooms: usize,
) -> Vec<Option<Vec<(i64, i64)>>> {
    let mut result = vec![None; shifts.len()];
    let Some(last) = shifts.iter().rposition(|s| s.visit_at_end) else {
        return result;
    };
    let mut pairs = vec![(0_i64, 0_i64)];
    let mut stored = 0;
    for i in (0..=last).rev() {
        let combine = || -> Option<Vec<(i64, i64)>> {
            let seconds = shifts[i].end.checked_sub(shifts[i].start)?;
            if seconds <= 0 || pairs.len().checked_mul(rooms + 1)? > 8192 {
                return None;
            }
            let mut next = Vec::with_capacity(pairs.len() * (rooms + 1));
            for g in 0..=rooms {
                let gold = seconds.checked_mul(*speed.gold_rates.get(g)?)?;
                let exp = seconds.checked_mul(*speed.experience_rates.get(rooms - g)?)?;
                for &(a, b) in &pairs {
                    next.push((a.checked_add(gold)?, b.checked_add(exp)?));
                }
            }
            next.sort_unstable_by_key(|&(g, e)| (Reverse(g), Reverse(e)));
            let mut best = -1;
            next.retain(|&(_, xp)| {
                if best >= xp {
                    false
                } else {
                    best = xp;
                    true
                }
            });
            Some(next)
        };
        let Some(next) = combine() else { break };
        stored += next.len();
        if stored > 32_768 {
            break;
        }
        result[i] = Some(next.clone());
        pairs = next;
    }
    result
}

impl Work {
    // t 是所有站用于非赤金配方的总秒数。以各班时长的最大公约数为单位，
    // 枚举一班里有几站生产赤金。表中保留至少占用 t 时还能分给赤金的最大工时。
    pub(super) fn gold_work(&self, shifts: &[Shift]) -> Option<(i64, Vec<i64>)> {
        let last = shifts.iter().rposition(|s| s.visit_at_end)?;
        let shifts = &shifts[..=last];
        let rooms = self.stations.len();
        let mut unit = 0;
        for s in shifts {
            let mut d = s.end.checked_sub(s.start)?;
            if d <= 0 {
                return None;
            }
            while d != 0 {
                (unit, d) = (d, unit % d);
            }
        }
        let mut dp = vec![0_i64];
        for s in shifts {
            let duration = s.end - s.start;
            let width = usize::try_from(duration / unit).ok()?;
            let size = dp.len().checked_add(rooms.checked_mul(width)?)?;
            if size > 4096 {
                return None;
            }
            let mut next = vec![-1; size];
            for (g, &rate) in self.speed.gold_rates.iter().enumerate() {
                let work = duration.checked_mul(rate)?;
                let lost = (rooms - g) * width;
                for (t, &prior) in dp.iter().enumerate() {
                    if prior >= 0 {
                        next[t + lost] = next[t + lost].max(prior.checked_add(work)?);
                    }
                }
            }
            dp = next;
        }
        for i in (1..dp.len()).rev() {
            dp[i - 1] = dp[i - 1].max(dp[i]);
        }
        Some((unit, dp))
    }

    // 先合并各站的整批产量和每班配方预算，避免同一对产出依赖互不相容的配方。
    pub(super) fn recipe_cases(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
        shared_points: i64,
        opening_actions: Option<OpeningConstraint<'_>>,
        hard_target: Option<ProductionTarget>,
        comparison: Option<candidates::Rank>,
        value: &impl Fn(i64, i64, PairLane) -> Option<candidates::Rank>,
    ) -> Option<RecipeCases> {
        let (first, second) = match shifts {
            [first] => (first, None),
            [first, second] => (first, Some(second)),
            _ => return None,
        };
        if !first.can_plan() || !first.visit_at_end || second.is_some_and(|s| !s.visit_at_end) || self.stations.len() > 4 {
            return None;
        }
        let durations = [first.end.checked_sub(first.start)?, second.map_or(Some(0), |s| s.end.checked_sub(s.start))?];
        let levels = shifts.len();
        let mask = opening_actions.filter(|s| s.exact_recipes).and_then(|s| self.opening_mask(model, state, s.actions));
        let mut opening = Vec::new();
        let mut first_history = Vec::new();
        let anchored = rules::accrue::building_clock(state) == Some(first.start);
        for station in &self.stations {
            let progress = factory_progress(state, &station.id, first.start)?;
            let id = current_formula(state, &station.id)?;
            let item = &model.formulas.get(&id)?.item_id;
            let mut cap = self.speed.single_rate;
            if let Some(selection) = opening_actions.filter(|s| s.fixed_factory_prefix.is_none_or(|ids| ids.contains(&station.id))) {
                let actions = selection.actions;
                let initial = room_ids(state, &station.id);
                let selected = actions.iter().find_map(|action| match action {
                    Action::Assign(slot, ids) if slot == &station.id => Some(ids.as_slice()),
                    _ => None,
                }).unwrap_or(&initial);
                cap = self.opening_crew_peak(state, &station.id, selected, first.start).unwrap_or(cap);
            }
            let older = anchored.then(|| {
                let raw = retained_factory_rate(state, &station.id)?;
                let prior = self.fresh_crew_peak(&room_ids(state, &station.id))?;
                Some(raw.max(prior.min(self.speed.single_rate)))
            }).flatten().unwrap_or(self.speed.single_rate);
            first_history.push(older);
            opening.push((progress, item == GOLD_BAR, model.exp_items.contains_key(item), cap));
        }
        let batch = |gold: bool| if gold { self.gold } else { self.experience };
        let width = 1 << self.stations.len();
        let mut ranks = vec![None; width];
        let mut final_by_opening = second.filter(|s| opening_actions.is_none() && s.can_plan() && first.end == s.start)
            .map(|_| vec![vec![None; width]; width]);
        let has_batch_targets = levels == 1 || final_by_opening.is_some();
        let hard_needs = hard_target.filter(|_| has_batch_targets).and_then(|target| {
            Some([ceil_batches(target.gold, self.gold)?, ceil_batches(target.experience, self.experience)?])
        });
        let compare = final_by_opening.as_ref().and(comparison);
        let infer_needs = hard_needs.is_some() || compare.is_some();
        let mut minimum_opening_rates = infer_needs.then(|| vec![None::<Vec<i64>>; width]);
        let mut minimum_first_rates_by_pair = (infer_needs && final_by_opening.is_some()).then(|| vec![vec![None::<Vec<i64>>; width]; width]);
        let mut minimum_final_rates = (infer_needs && final_by_opening.is_some()).then(|| vec![vec![None::<Vec<i64>>; width]; width]);
        let mut improvement_pairs = compare.map(|_| vec![vec![None::<ImprovementPair>; width]; width]);
        let mut patterns = 0;
        let mut mixed_staff_tightened_patterns = 0;
        let mut opening_staff_floor_cuts = 0;
        let mut staged_history: BTreeMap<usize, Option<Vec<i64>>> = BTreeMap::new();
        'pattern: for code in 0..(1_usize << (levels * self.stations.len())) {
            let mut opening_mask = 0;
            let mut final_mask = 0;
            let mut gold_counts = [0; 2];
            let mut local = [0_i64; 2];
            let mut pieces = Vec::new();
            let mut credits = [0_i64; 2];
            let mut first_projection = Vec::new();
            let mut first_rates = Vec::new();
            let mut separate_final = [0_i64; 2];
            let mut improving_frontier = Vec::new();
            for (i, station) in self.stations.iter().enumerate() {
                let a = code & (1 << (levels * i)) != 0;
                let b = if levels == 1 { a } else { code & (1 << (levels * i + 1)) != 0 };
                if ((a || b) && !station.gold) || ((!a || !b) && !station.experience) {
                    continue 'pattern;
                }
                opening_mask |= usize::from(a) << i;
                final_mask |= usize::from(b) << i;
                gold_counts[0] += usize::from(a);
                gold_counts[1] += usize::from(b);
                let (progress, old_gold, old_exp, opening_rate) = opening[i];
                let carry = if (a && old_gold) || (!a && old_exp) { progress } else { 0 };
                credits[usize::from(!a)] += carry + durations[0];
                credits[usize::from(!b)] += durations[1];
                let one = durations[0] * opening_rate + durations[0] + carry;
                let two = durations[1] * self.speed.single_rate + durations[1];
                let same_credit = if a == b { two } else { 0 };
                let first_batches = (one + same_credit) / SCALE / batch(a).points;
                local[usize::from(!a)] += first_batches;
                let last_batches = if a == b { first_batches } else { two / SCALE / batch(b).points };
                if a != b { local[usize::from(!b)] += last_batches; }
                if improvement_pairs.is_some() {
                    first_projection.push((usize::from(!a), carry + durations[0] + same_credit, batch(a).points));
                    first_rates.push(opening_rate);
                    if a != b { separate_final[usize::from(!b)] += last_batches; }
                }
                if minimum_opening_rates.is_some() {
                    pieces.push((a, b, first_batches, last_batches, carry, same_credit, if a == b { one } else { 0 }));
                }
            }
            if mask.is_some_and(|chosen| opening_mask != chosen) { continue; }
            patterns += 1;
            let stable_two_visits = anchored && opening_actions.is_none() && self.stations.len() <= 3
                && second.is_some_and(|s| s.can_plan() && first.end == s.start);
            let history = if stable_two_visits {
                staged_history.entry(opening_mask).or_insert_with(|| {
                    self.history_after_recipe_prefix(model, state, first.start, opening_mask)
                        .map(|raw| raw.into_iter().zip(&first_history).map(|(new, old)| new.min(*old)).collect())
                }).as_deref().unwrap_or(&first_history)
            } else { &first_history };
            let mixed_work = self.speed.mixed_supports.iter()
                .filter(|_| stable_two_visits || (opening_mask != 0 && opening_mask + 1 != width))
                .filter_map(|support| {
                let [g,e] = support.weights.map(i128::from);
                let independent = |j: usize| {
                    let gold = gold_counts[j];
                    let exp = self.stations.len() - gold;
                    g.checked_mul(i128::from(self.speed.gold_rates[gold]))?
                        .checked_add(e.checked_mul(i128::from(self.speed.experience_rates[exp]))?)
                };
                let first = i128::from(support.at(opening_mask, history)?).min(independent(0)?)
                    .checked_mul(i128::from(durations[0]))?;
                let second = independent(1)?.checked_mul(i128::from(durations[1]))?;
                let mut work = first.checked_add(second)?;
                if stable_two_visits {
                    if let Some(joint) = support.paired_work(opening_mask, final_mask, history, durations) {
                        work = work.min(joint);
                    }
                }
                let credit = g.checked_mul(i128::from(credits[0]))?
                    .checked_add(e.checked_mul(i128::from(credits[1]))?)?;
                Some((g,e,work.checked_add(credit)?))
            }).collect::<Vec<_>>();
            for (j, gold) in gold_counts.into_iter().enumerate() {
                let exp = self.stations.len() - gold;
                credits[0] += durations[j] * self.speed.gold_rates[gold];
                credits[1] += durations[j] * self.speed.experience_rates[exp];
            }
            let bars = local[0].min(credits[0] / SCALE / self.gold.points);
            let records = local[1].min(credits[1] / SCALE / self.experience.points);
            if records > 10_000 { return None; }
            let mut this_rank = None;
            let mut mixed_tightened = false;
            let mut improving_products: Option<[i64; 2]> = None;
            'outputs: for n in 0..=records {
                let points = shared_points - n * self.experience.points;
                if points < 0 { break; }
                let independent_gold = bars.min(points / self.gold.points);
                let mut g = independent_gold;
                for &(wg, we, work) in &mixed_work {
                    let uses = we * i128::from(n) * i128::from(self.experience.points) * i128::from(SCALE);
                    let remaining = work - uses;
                    if remaining < 0 { mixed_tightened = true; continue 'outputs; }
                    let unit = wg * i128::from(self.gold.points) * i128::from(SCALE);
                    g = g.min(i64::try_from(remaining / unit).unwrap_or(i64::MAX));
                }
                mixed_tightened |= g < independent_gold;
                let xp = n * self.experience.output;
                let lane = PairLane::Recipe(opening_mask);
                let rank = value(g * self.gold.output, xp, lane);
                if let Some(reference) = compare.filter(|&floor| rank.is_some_and(|bound| bound > floor)) {
                    let minimum = first_potential_gold(g, |bars| value(bars * self.gold.output, xp, lane)
                        .is_some_and(|upper| upper > reference));
                    improving_frontier.push([minimum, n]);
                    improving_products = Some(improving_products.map_or([minimum, n], |old|
                        [old[0].min(minimum), old[1].min(n)]));
                }
                this_rank = this_rank.max(rank);
            }
            mixed_staff_tightened_patterns += usize::from(mixed_tightened);
            // Product minima describe only strict improvements, not the
            // reference itself or the feasibility of this whole recipe.
            let mut needs = if compare.is_some() {
                improving_products.map(|mut by_rank| {
                    if let Some(hard) = hard_needs {
                        by_rank[0] = by_rank[0].max(hard[0]);
                        by_rank[1] = by_rank[1].max(hard[1]);
                    }
                    by_rank
                })
            } else { hard_needs };
            let mut first_values = if this_rank.is_some() {
                needs.map(|needs| pieces.iter().map(|&(gold, _, own, _, carry, last, _)| {
                    let i = usize::from(!gold);
                    minimum_opening_rate(needs[i], local[i] - own, batch(gold).points, durations[0], carry, last)
                        .unwrap_or(0)
                }).collect::<Vec<_>>())
            } else { None };
            if stable_two_visits && first_values.as_ref().is_some_and(|floors| {
                self.speed.mixed_supports.first().and_then(|support|
                    support.opening_floors_possible(opening_mask, history, floors)) == Some(false)
            }) {
                opening_staff_floor_cuts += 1;
                let Some(reference) = compare else { continue 'pattern; };
                // The floors can be conditional on beating the full rank.
                // In that case the path is dominated, not infeasible.
                this_rank = this_rank.map(|upper| upper.min(reference));
                improving_frontier.clear();
                first_values = None;
                needs = None;
            }
            if let Some(table) = &mut improvement_pairs {
                // n increases. Ignore a point only if a prior point needs no
                // more Gold and no more EXP. Each two-period binary mask pair
                // corresponds to just one enumerated pattern.
                let mut smallest = i64::MAX;
                improving_frontier.retain(|&[g, _]| {
                    if g >= smallest { false } else { smallest = g; true }
                });
                table[opening_mask][final_mask] = Some(ImprovementPair {
                    first: first_projection, max_rate: first_rates, first_seconds: durations[0],
                    separate_final, requirements: improving_frontier,
                });
            }
            ranks[opening_mask] = ranks[opening_mask].max(this_rank);
            if let Some(table) = &mut final_by_opening {
                let cell = &mut table[opening_mask][final_mask];
                *cell = (*cell).max(this_rank);
            }
            if this_rank.is_some() {
                if let Some((table, values)) = minimum_opening_rates.as_mut().zip(first_values) {
                    if let Some(per_pair) = &mut minimum_first_rates_by_pair {
                        per_pair[opening_mask][final_mask] = Some(values.clone());
                    }
                    let row = &mut table[opening_mask];
                    if let Some(prior) = row {
                        for (weakest, bound) in prior.iter_mut().zip(values) { *weakest = (*weakest).min(bound); }
                    } else { *row = Some(values); }
                }
                if let Some((table, needs)) = minimum_final_rates.as_mut().zip(needs) {
                    let values = pieces.into_iter().map(|(_, gold, _, own, _, _, first)| {
                        let i = usize::from(!gold);
                        minimum_opening_rate(needs[i], local[i] - own, batch(gold).points, durations[1], 0, first)
                            .unwrap_or(0)
                    }).collect::<Vec<_>>();
                    let cell = &mut table[opening_mask][final_mask];
                    if let Some(prior) = cell {
                        for (weakest, bound) in prior.iter_mut().zip(values) { *weakest = (*weakest).min(bound); }
                    } else { *cell = Some(values); }
                }
            }
        }
        (patterns > 0).then_some(RecipeCases { patterns, mixed_staff_tightened_patterns, opening_staff_floor_cuts, replayed_recipe_history_masks: staged_history.values().filter(|h| h.is_some()).count(), ranks, final_by_opening, minimum_opening_rates, minimum_first_rates_by_pair, minimum_final_rates, improvement_pairs })
    }
}
