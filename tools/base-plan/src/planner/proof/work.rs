//! 全站共享生产点上界与逐站换方的整数产出上界。
use super::*;
use anyhow::Context as _;
use std::cmp::Reverse;

const SCALE: i64 = 10_000;

#[derive(Clone, Copy, PartialEq)]
struct Batch {
    points: i64,
    output: i64,
}

struct Station {
    id: String,
    gold: bool,
    experience: bool,
}

pub(super) struct Work {
    pub(super) speed: rules::room_speed::ManufactureSpeedCeiling,
    stations: Vec<Station>,
    gold: Batch,
    experience: Batch,
    product_work_suffixes: Vec<Option<Vec<(i64, i64)>>>,
    observed_recipe_types: BTreeMap<String, bool>,
    ranked_opening_members: Vec<(i64, i64)>,
}

#[derive(Clone, Copy)]
pub(super) enum PairLane {
    Work,
    Recipe(usize),
}

pub(super) struct Output {
    pub(super) bars: i64,
    pub(super) exp: i64,
    pub(super) rank: Option<candidates::Rank>,
    pub(super) product_frontier_size: Option<usize>,
    pub(super) station_frontier: bool,
    pub(super) recipe_cases: Option<RecipeCases>,
}

#[derive(Clone, Copy)]
pub(super) struct OpeningConstraint<'a> {
    pub(super) actions: &'a [Action],
    pub(super) exact_recipes: bool,
    pub(super) fixed_traders: bool,
    pub(super) fixed_factory_prefix: Option<&'a [String]>,
}

#[derive(Clone, Copy)]
pub(super) struct ProductionTarget {
    pub(super) gold: i64,
    pub(super) experience: i64,
}

#[derive(Clone)]
pub(super) struct RecipeCases {
    pub(super) mixed_staff_tightened_patterns: usize,
    pub(super) opening_staff_floor_cuts: usize,
    pub(super) replayed_recipe_history_masks: usize,
    pub(super) patterns: usize,
    pub(super) ranks: Vec<Option<candidates::Rank>>,
    pub(super) final_by_opening: Option<Vec<Vec<Option<candidates::Rank>>>>,
    pub(super) minimum_opening_rates: Option<Vec<Option<Vec<i64>>>>,
    pub(super) minimum_first_rates_by_pair: Option<Vec<Vec<Option<Vec<i64>>>>>,
    pub(super) minimum_final_rates: Option<Vec<Vec<Option<Vec<i64>>>>>,
    pub(super) improvement_pairs: Option<Vec<Vec<Option<ImprovementPair>>>>,
}

#[derive(Clone)]
pub(super) struct ImprovementPair {
    // Room i: first product, fixed imported/same-product second work, divisor.
    first: Vec<(usize, i64, i64)>,
    max_rate: Vec<i64>,
    first_seconds: i64,
    separate_final: [i64; 2],
    // Only achievable relaxation points that can strictly improve.
    // Requirement coordinates are counts of each product's integer batches.
    requirements: Vec<[i64; 2]>,
}

impl ImprovementPair {
    pub(super) fn fits(&self, caps: &[Option<i64>]) -> bool {
        if caps.len() != self.first.len() { return true; }
        let mut products = self.separate_final;
        for (i, &(kind, credit, denom)) in self.first.iter().enumerate() {
            let rate = caps[i].map_or(self.max_rate[i], |r| r.min(self.max_rate[i]));
            let work = i128::from(rate) * i128::from(self.first_seconds) + i128::from(credit);
            let batches = work / i128::from(SCALE) / i128::from(denom);
            let Some(total) = i64::try_from(batches).ok().and_then(|n| products[kind].checked_add(n)) else { return true; };
            products[kind] = total;
        }
        self.requirements.iter().any(|[g, x]| products[0] >= *g && products[1] >= *x)
    }
}

// Invert an optimistic integer batch bound. The other stations and the
// same-product second phase are already granted their full capacity.
fn minimum_opening_rate(
    batches: i64, elsewhere: i64, batch_work: i64, duration: i64, carry: i64, second: i64,
) -> Option<i64> {
    if batch_work <= 0 || duration <= 0 || elsewhere < 0 || carry < 0 || second < 0 { return None; }
    let room = i128::from(batches).saturating_sub(i128::from(elsewhere)).max(0);
    let need = room.checked_mul(i128::from(batch_work))?.checked_mul(i128::from(SCALE))?
        .saturating_sub(i128::from(carry) + i128::from(second) + i128::from(duration)).max(0);
    let duration = i128::from(duration);
    i64::try_from(need.checked_add(duration - 1)? / duration).ok()
}

pub(super) fn filter_factory_pairs(paths: &[Option<Vec<i64>>], mut active: u32, station: usize, cap: i64) -> u32 {
    if paths.len() > u32::BITS as usize { return active; }
    for (i, rates) in paths.iter().enumerate() {
        if rates.as_ref().and_then(|row| row.get(station)).is_some_and(|need| cap < *need) {
            active &= !(1_u32 << i);
        }
    }
    active
}

/// A monotone upper rank at fixed experience can only get stronger as we
/// grant more Gold: the same cash and ending balance remain affordable.
fn first_potential_gold(mut hi: i64, wins: impl Fn(i64) -> bool) -> i64 {
    let mut lo = 0;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if wins(mid) { hi = mid; } else { lo = mid + 1; }
    }
    lo
}

fn ceil_batches(output: i64, batch: Batch) -> Option<i64> {
    if output <= 0 { return Some(0); }
    if batch.output <= 0 { return None; }
    Some(output / batch.output + i64::from(output % batch.output != 0))
}

/// Cached by suffix: at each factory count, at most the remaining factories
/// can earn EXP work. Dominated pairs stay dominated after any future shift.
fn product_work(
    speed: &rules::room_speed::ManufactureSpeedCeiling,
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

pub(super) struct ObservedFactoryCaps {
    pub(super) viable: bool,
    pub(super) terminal_masks: Option<u32>,
}

impl Work {
    pub(super) fn observed_factory_caps(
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

    fn fresh_crew_peak(&self, team: &[i64]) -> Option<i64> {
        team.iter().copied().filter(|&id| id > 0).try_fold(self.speed.opening_team_base, |sum, id| {
            sum.checked_add(self.speed.opening_member_rates.get(&id).copied().flatten()?)
        })
    }

    pub(super) fn partial_opening_crew_peak(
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
        self.opening_crew_peak_inner(state, id, allowed_best, start)
    }

    fn observed_factory_peak(&self, state: &mut PlayerState, id: &str, start: i64) -> Option<i64> {
        if state.get_i64(&["building", "rooms", "MANUFACTURE", id, "lastUpdateTime"])? < start { return None; }
        let team = room_ids(state, id);
        if rules::manufacture::staffing_timeline_enabled(state) && team.iter().all(|&id| id <= 0) { return Some(0); }
        let retained = state.get_f64(&["building", "rooms", "MANUFACTURE", id, "buff", "speed"])?;
        if !retained.is_finite() { return None; }
        let retained = ((1.0 + retained.max(0.0)) * SCALE as f64).ceil() as i64;
        if retained > self.speed.single_rate { return None; }
        // At this point the old team has already left. Later projection
        // failures can only retain a value from this current team or this
        // observed opening, not some larger hypothetical earlier write.
        Some(retained.max(self.fresh_crew_peak(&team)?))
    }

    pub(super) fn factory_index(&self, id: &str) -> Option<usize> {
        self.stations.iter().position(|room| room.id == id)
    }

    pub(super) fn opening_crew_peak(
        &self, state: &mut PlayerState, id: &str, chosen: &[i64], start: i64,
    ) -> Option<i64> {
        if state.get_i64(&["building", "rooms", "MANUFACTURE", id, "lastUpdateTime"])? < start { return None; }
        if rules::manufacture::staffing_timeline_enabled(state) && chosen.iter().all(|&id| id <= 0) {
            return Some(0);
        }
        self.opening_crew_peak_inner(state, id, self.fresh_crew_peak(chosen)?, start)
    }

    pub(super) fn crew_peak_with_fixed_control(
        &self, state: &mut PlayerState, id: &str, chosen: &[i64], start: i64, bounded_base: i64,
    ) -> Option<i64> {
        if state.get_i64(&["building", "rooms", "MANUFACTURE", id, "lastUpdateTime"])? < start { return None; }
        let old = state.get_f64(&["building", "rooms", "MANUFACTURE", id, "buff", "speed"])?;
        if !old.is_finite() { return None; }
        // Unlike the fast empty-case bound, this also keeps imported old
        // rates when an empty assignment might prevent reprojection.
        let before = room_ids(state, id);
        let fresh = |crew: &[i64]| self.fresh_crew_peak(crew)?
            .checked_sub(self.speed.opening_team_base)?.checked_add(bounded_base);
        let saved = ((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64;
        Some(saved.max(fresh(chosen)?).max(fresh(&before)?).min(self.speed.single_rate))
    }

    fn opening_crew_peak_inner(
        &self, state: &mut PlayerState, id: &str, chosen_peak: i64, start: i64,
    ) -> Option<i64> {
        if state.get_i64(&["building", "rooms", "MANUFACTURE", id, "lastUpdateTime"])? < start {
            return None;
        }
        let old = state.get_f64(&["building", "rooms", "MANUFACTURE", id, "buff", "speed"])?;
        if !old.is_finite() { return None; }
        let initial = room_ids(state, id);
        // One same-time complete assignment. Other room assignments can
        // only remove members, so keep either peak and any older projection.
        let old_ceiling = ((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64;
        Some(self.fresh_crew_peak(&initial)?.max(chosen_peak)
            .max(old_ceiling).min(self.speed.single_rate))
    }

    /// Necessary rate for each first roster if the target requires almost
    /// every producible bar. Prior ready output is accounted by Envelope.
    pub(super) fn gold_opening_min_rate(
        &self, model: &Model<'_>, state: &mut PlayerState, shifts: &[Shift], required: i64,
    ) -> Option<(i64, i64, super::gold_requirement::GoldBatchNeed)> {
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
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            if state.get_i64(&path("lastUpdateTime"))? < first.start { return None; }
            let progress = state.get_f64(&path("processPoint"))?;
            if !progress.is_finite() || !(0.0..=1e9).contains(&progress) { return None; }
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
                (progress * SCALE as f64).ceil() as i128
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
        let interval = super::gold_requirement::GoldBatchNeed {
            rooms: std::array::from_fn(|i| self.stations[i].id.clone()),
            min_rate, credit: first_credit, bars: i64::try_from(required).ok()?, first_seconds: d0, unit,
            second_room_work, second_layout_work: (i128::from(d1) * i128::from(second_total_rate)).min(3 * second_room_work),
        };
        // Individual rooms may each reach their peak, but not all at once.
        // For the cash-to-premium implication use both independent caps:
        // all physical station maxima, and all Gold work in the joint
        // layout after gifting every already stored Gold point.
        let peak_gold = self.speed.gold_rates.iter().take(4).copied().max()?.checked_add(3)?;
        let joint_work = i128::from(d0.checked_add(d1)?).checked_mul(i128::from(peak_gold))?
            .checked_add(first_credit.into_iter().sum())?;
        Some((minimum, i64::try_from(total.min(joint_work / unit)).ok()?, interval))
    }

    // 每班每站只用一种配方。给定作战记录批数，保留最多能同时生产的赤金批数。
    // 总工时界仍会在合并后约束实际批数，因此每站也允许少生产一些记录。
    fn station_frontier(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Option<Vec<i64>> {
        let last = shifts.iter().rposition(|s| s.visit_at_end)?;
        if last >= 168 {
            return None;
        }
        let mut frontier = vec![0_i64];
        for station in &self.stations {
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            let start = shifts[0].start;
            if state
                .get_i64(&path("lastUpdateTime"))
                .is_some_and(|t| t < start)
            {
                return None;
            }
            let progress = (state
                .get_f64(&path("processPoint"))
                .unwrap_or_default()
                .max(0.0)
                * SCALE as f64)
                .ceil() as i64;
            let formula = current_formula(state, &station.id);
            let item = formula
                .as_ref()
                .and_then(|id| model.formulas.get(id))
                .map(|f| &f.item_id);
            let old_gold = item.is_some_and(|s| s == GOLD_BAR);
            let old_exp = item.is_some_and(|s| model.exp_items.contains_key(s));
            // dp[i][n] 是前 i 班产出 n 批记录时最多的赤金批数。枚举最后一段
            // 连续生产的起点，同配方连续段可合并，只有开场延续原配方才能带入进度。
            let mut dp = vec![vec![0_i64]];
            for end in 0..=last {
                let mut row = Vec::new();
                for (first, prev) in dp.iter().enumerate() {
                    let elapsed = shifts[end].end - shifts[first].start;
                    let points = elapsed.checked_mul(self.speed.single_rate.checked_add(1)?)?;
                    let count = |keep: bool, batch: Batch| {
                        (points + if first == 0 && keep { progress } else { 0 })
                            / SCALE
                            / batch.points
                    };
                    let gold = if station.gold {
                        count(old_gold, self.gold)
                    } else {
                        0
                    };
                    let n = if station.experience {
                        count(old_exp, self.experience) as usize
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

    pub(super) fn new(
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Result<Self> {
        let mut stations = Vec::new();
        let mut gold = None;
        let mut experience = None;
        let mut seats = None;
        let mut recipes = BTreeSet::new();
        let mut gold_recipes = BTreeSet::new();
        let mut experience_recipes = BTreeSet::new();
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if *seats.get_or_insert(room.seats) != room.seats {
                bail!("不同座位数的制造站须分别界定");
            }
            let mut station = Station {
                id: room.id.clone(),
                gold: false,
                experience: false,
            };
            let current = current_formula(state, &room.id).context("未设置现用配方")?;
            for recipe in std::iter::once(&current)
                .chain(&room.production.options)
                .chain(&room.production.mandatory)
            {
                let f = model.formulas.get(recipe).context("内容包缺少启用的配方")?;
                recipes.insert(recipe.clone());
                let (target, value) = if f.item_id == GOLD_BAR {
                    gold_recipes.insert(recipe.clone());
                    station.gold = true;
                    (&mut gold, 1)
                } else if let Some(&exp) = model.exp_items.get(&f.item_id) {
                    experience_recipes.insert(recipe.clone());
                    station.experience = true;
                    (&mut experience, exp)
                } else {
                    continue;
                };
                let batch = Batch {
                    points: f.cost_point,
                    output: f.count.checked_mul(value).context("每批产量超出计算范围")?,
                };
                // 多档配方不能直接按最好的一档整除，余量可能还能生产低档产品。
                ensure!(
                    batch.points > 0 && batch.output > 0 && *target.get_or_insert(batch) == batch,
                    "同类配方包含不同批次规格，工时界不适用"
                );
            }
            stations.push(station);
        }
        let speed = rules::room_speed::manufacture_speed_ceiling(
            model.package,
            state,
            stations.len(),
            seats.context("没有可用制造站")?,
            &recipes,
            &gold_recipes,
            &experience_recipes,
        )
        .map_err(anyhow::Error::msg)?;
        let absent = Batch {
            points: 1,
            output: 0,
        };
        let product_work_suffixes = product_work(&speed, shifts, stations.len());
        let mut ranked_opening_members = speed.opening_member_rates.iter()
            .filter_map(|(&id, &gain)| gain.map(|gain| (gain, id))).collect::<Vec<_>>();
        ranked_opening_members.sort_unstable_by_key(|row| Reverse(*row));
        Ok(Self {
            speed,
            stations,
            gold: gold.unwrap_or(absent),
            experience: experience.unwrap_or(absent),
            product_work_suffixes,
            ranked_opening_members,
            observed_recipe_types: gold_recipes.into_iter().map(|id| (id, true))
                .chain(experience_recipes.into_iter().map(|id| (id, false))).collect(),
        })
    }

    /// Work::new admits this lane only when every actual opening and
    /// allowed Experience recipe has this same positive batch output.
    pub(super) fn experience_batch_quantum(&self) -> Option<i64> {
        (self.experience.output > 0).then_some(self.experience.output)
    }
    // t 是所有站用于非赤金配方的总秒数。以各班时长的最大公约数为单位，
    // 枚举一班里有几站生产赤金。表中保留至少占用 t 时还能分给赤金的最大工时。
    fn gold_work(&self, shifts: &[Shift]) -> Option<(i64, Vec<i64>)> {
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

    // Combine per-station batch floors and per-period product budgets BEFORE
    // maximizing over recipe choices. Separate frontiers can otherwise use
    // different recipe trajectories to justify one pair of outputs.
    fn recipe_cases(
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
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            if state.get_i64(&path("lastUpdateTime"))? < first.start { return None; }
            let progress = state.get_f64(&path("processPoint"))?;
            if !progress.is_finite() || progress < 0.0 || progress > 1e9 { return None; }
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
                let old_speed = state.get_f64(&["building","rooms","MANUFACTURE",&station.id,"buff","speed"])?;
                if !old_speed.is_finite() { return None; }
                let raw = ((1.0 + old_speed.max(0.0)) * SCALE as f64).ceil() as i64;
                let prior = room_ids(state, &station.id);
                self.opening_crew_peak_inner(state, &station.id, self.fresh_crew_peak(&prior)?, first.start)
                    .map(|peak| peak.max(raw))
            }).flatten().unwrap_or(self.speed.single_rate);
            first_history.push(older);
            opening.push(((progress * SCALE as f64).ceil() as i64, item == GOLD_BAR,
                model.exp_items.contains_key(item), cap));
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


    /// Replay exactly the prefix that precedes every staffing action for
    /// this canonical product mask. Changes are made on a scratch fork,
    /// at the true planning clock and without any extra collection.
    pub(super) fn history_after_recipe_prefix(
        &self, model: &Model<'_>, state: &mut PlayerState, start: i64, mask: usize,
    ) -> Option<Vec<i64>> {
        if rules::accrue::building_clock(state) != Some(start)
            || model.options.orundum.is_some() || model.options.max_drones != 0
            || model.options.drain_natural_drones
            || model.rooms.iter().filter(|r| r.kind == "TRADING").any(|r|
                state.get_str(&["building", "rooms", "TRADING", &r.id, "strategy"]).as_deref() != Some("O_GOLD"))
        { return None; }
        let support = self.speed.mixed_supports.first()?;
        let mut staged = state.fork();
        let mut prefix = Vec::new();
        let mut wanted = BTreeMap::new();
        // Frame::with_order appends all formula choices in model-room
        // order, ahead of the sorted staffing changes.
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if !room.production.enabled || room.production.mandatory.is_some() { return None; }
            let index = self.stations.iter().position(|s| s.id == room.id)?;
            let gold = mask & (1 << index) != 0;
            let path = ["building", "rooms", "MANUFACTURE", &room.id];
            if staged.get_i64(&[path[0],path[1],path[2],path[3],"state"]) != Some(1)
                || staged.get_i64(&[path[0],path[1],path[2],path[3],"lastUpdateTime"]).is_none_or(|t| t < start) {
                return None;
            }
            let current = current_formula(&mut staged, &room.id)?;
            let mut candidates = std::iter::once(&current).chain(room.production.options.iter())
                .filter(|f| self.observed_recipe_types.get(f.as_str()) == Some(&gold))
                .collect::<BTreeSet<_>>();
            if candidates.len() != 1 { return None; }
            let chosen = candidates.pop_first()?.as_str().to_owned();
            if chosen != current { prefix.push(Action::Formula(room.id.clone(), chosen.clone(), None)); }
            wanted.insert(room.id.clone(), (chosen, gold));
        }
        if wanted.len() != self.stations.len() { return None; }
        // A future room anchor only withholds work. Recipe changes may
        // set it to this actual planning time, never earlier; do not
        // advance the building or spend any time before the first action.
        let (applied, moves) = model.apply_actions(&mut staged, &prefix, start).ok()??;
        // apply_actions has no per-call tick/finalize; splitting before
        // staffing does not affect staff counting or the underlying state.
        if moves != 0 || applied.len() != prefix.len()
            || rules::accrue::building_clock(&mut staged) != Some(start) { return None; }
        self.stations.iter().map(|station| {
            let (chosen, gold) = wanted.get(&station.id)?;
            let slot = &station.id;
            if current_formula(&mut staged, slot).as_ref() != Some(chosen)
                || staged.get_i64(&["building","rooms","MANUFACTURE",slot,"lastUpdateTime"]).is_none_or(|t| t < start) {
                return None;
            }
            let speed = staged.get_f64(&["building","rooms","MANUFACTURE",slot,"buff","speed"])?;
            if !speed.is_finite() { return None; }
            let raw = ((1.0 + speed.max(0.0)) * SCALE as f64).ceil() as i64;
            let initial = room_ids(state, slot);
            let at_prefix = room_ids(&mut staged, slot);
            if at_prefix != initial { return None; }
            // The original/retained crew can subsequently lose people,
            // never fill a vacant seat before this room's own assignment.
            // After that assignment, any successful projection belongs
            // to the fresh case. A failed refresh keeps an earlier value.
            support.product_roster_peak(*gold, &at_prefix).map(|fresh| fresh.max(raw))
        }).collect()
    }

    pub(super) fn opening_mask(&self, model: &Model<'_>, state: &mut PlayerState, actions: &[Action]) -> Option<usize> {
        self.stations.iter().enumerate().try_fold(0, |mask, (i, station)| {
            let override_id = actions.iter().rev().find_map(|action| match action {
                Action::Formula(slot, id, _) if slot == &station.id => Some(id.as_str()),
                _ => None,
            });
            let mandatory = model.rooms.iter().find(|room| room.id == station.id)?.production.mandatory.as_deref();
            let stored;
            let recipe = match override_id.or(mandatory) {
                Some(id) => id,
                None => {
                    stored = current_formula(state, &station.id)?;
                    stored.as_str()
                }
            };
            let item = &model.formulas.get(recipe)?.item_id;
            if item == GOLD_BAR { Some(mask | (1 << i)) }
            else if model.exp_items.contains_key(item) { Some(mask) }
            else { None }
        })
    }

    pub(super) fn output(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
        seconds: i64,
        opening_actions: Option<OpeningConstraint<'_>>,
        hard_target: Option<ProductionTarget>,
        comparison: Option<candidates::Rank>,
        value: impl Fn(i64, i64, PairLane) -> Option<candidates::Rank>,
    ) -> Option<Output> {
        let start = shifts[0].start;
        let mut shared = self.speed.total_rate.checked_mul(seconds)?;
        let single = self.speed.single_rate.checked_mul(seconds)?;
        let mut bars = 0;
        let mut records = 0;
        let mut gold_credit = 0_i64;
        let mut exp_credit = 0_i64;
        for station in &self.stations {
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            let last = state.get_i64(&path("lastUpdateTime")).unwrap_or(start);
            let lag = start.checked_sub(last)?.max(0);
            let progress = state
                .get_f64(&path("processPoint"))
                .unwrap_or_default()
                .max(0.0);
            let carry = lag
                .checked_mul(self.speed.single_rate)?
                .checked_add((progress * SCALE as f64).ceil() as i64)?;
            // 每次有效结算至少推进一秒。将每秒的浮点吸附误差放宽到万分之一点。
            let credit = carry.checked_add(seconds)?.checked_add(lag)?;
            let overhead = lag
                .checked_mul(self.speed.single_rate)?
                .checked_add(seconds)?
                .checked_add(lag)?;
            let current = current_formula(state, &station.id);
            let item = current
                .as_ref()
                .and_then(|id| model.formulas.get(id))
                .map(|f| &f.item_id);
            gold_credit = gold_credit.checked_add(if item.is_some_and(|id| id != GOLD_BAR) {
                overhead
            } else {
                credit
            })?;
            exp_credit = exp_credit.checked_add(
                if item.is_some_and(|id| !model.exp_items.contains_key(id)) {
                    overhead
                } else {
                    credit
                },
            )?;
            let local = single.checked_add(credit)?;
            if local > 1_000_000_000 * SCALE {
                return None;
            }
            shared = shared.checked_add(credit)?;
            let points = local / SCALE;
            if station.gold {
                bars += points / self.gold.points;
            }
            if station.experience {
                records += points / self.experience.points;
            }
        }
        let points = shared / SCALE;
        let mut bars = bars.min(points / self.gold.points);
        let mut records = records.min(points / self.experience.points);
        let gold_work = self.gold_work(shifts);
        let simultaneous = |n: i64| -> Option<i64> {
            let (unit, available) = gold_work.as_ref()?;
            let need = n
                .checked_mul(self.experience.points)?
                .checked_mul(SCALE)?
                .saturating_sub(exp_credit)
                .max(0);
            let step = unit.checked_mul(self.speed.single_rate)?;
            let occupied = need / step + i64::from(need % step != 0);
            let work = available
                .get(usize::try_from(occupied).ok()?)
                .copied()
                .unwrap_or(0);
            Some(work.checked_add(gold_credit)? / SCALE / self.gold.points)
        };
        bars = bars.min(simultaneous(0).unwrap_or(bars));
        let products = self
            .product_work_suffixes
            .len()
            .checked_sub(shifts.len())
            .and_then(|index| self.product_work_suffixes.get(index))
            .and_then(Option::as_ref);
        let product_bars = |n: i64| -> Option<i64> {
            let pairs = products.as_ref()?;
            let needed = n
                .checked_mul(self.experience.points)?
                .checked_mul(SCALE)?
                .saturating_sub(exp_credit)
                .max(0);
            pairs
                .get(pairs.partition_point(|&(_, xp)| xp < needed))
                .map(|&(gold, _)| gold.saturating_add(gold_credit) / SCALE / self.gold.points)
        };
        if let Some(pairs) = &products {
            let &(_, peak_exp) = pairs.last()?;
            records =
                records.min(peak_exp.checked_add(exp_credit)? / SCALE / self.experience.points);
            bars = bars.min(product_bars(0)?);
        }
        let frontier = self.station_frontier(model, state, shifts);
        if let Some(limits) = &frontier {
            bars = bars.min(limits[0]);
            records = records.min(limits.len() as i64 - 1);
        }
        // 固定经验批数后，剩余生产点全部用于赤金即为该切片的上界。
        if records > 10_000 {
            return None;
        }
        let rank = (0..=records)
            .filter_map(|n| {
                let local = frontier.as_ref().map_or(bars, |limits| limits[n as usize]);
                let local = local.min(simultaneous(n).unwrap_or(local));
                let local = local.min(product_bars(n).unwrap_or(local));
                let gold = local.min((points - n * self.experience.points) / self.gold.points);
                value(gold * self.gold.output, n * self.experience.output, PairLane::Work)
            })
            .max();
        let recipe_cases = self.recipe_cases(model, state, shifts, points, opening_actions, hard_target, comparison, &value);
        let rank = if let Some(cases) = &recipe_cases {
            rank.zip(cases.ranks.iter().flatten().max().copied()).map(|(a, b)| a.min(b))
        } else { rank };
        Some(Output {
            recipe_cases,
            bars: bars * self.gold.output,
            exp: records * self.experience.output,
            rank,
            product_frontier_size: products.map(Vec::len),
            station_frontier: frontier.is_some(),
        })
    }
}

#[cfg(test)]
mod rate_tests {
    #[test]
    fn paired_factory_work_requires_one_joint_integer_point() {
        let pair = super::ImprovementPair {
            first: vec![(0, 0, 10), (1, 0, 10), (0, 10000, 10)],
            max_rate: vec![10_000, 10_000, 10_000],
            first_seconds: 100,
            separate_final: [0, 2],
            requirements: vec![[18, 3], [6, 12]],
        };
        assert!(pair.fits(&[None, None, None]));
        assert!(pair.fits(&[Some(4_000), Some(10_000), Some(2_000)]));
        // This reaches each product's individual minimum, but neither
        // admissible strict-improvement point.
        assert!(!pair.fits(&[Some(4_000), Some(9_000), Some(2_000)]));
        assert!(pair.fits(&[Some(4_000)])); // unsupported alignment fails open
    }

    use super::*;

    #[test]
    fn gold_floor_matches_linear_scan_with_plateaus_and_full_rank_ties() {
        for budget in 0_i64..=4 {
            for cap in [750_i64, 4_200, 99_999] {
                let payout = |bars: i64| {
                    let long_jobs = (bars / 4).min(budget);
                    let mut cash = bars * 500 + long_jobs * 250;
                    if bars - long_jobs * 4 == 1 { cash -= if bars == 1 { 500 } else { 250 }; }
                    cash.min(cap)
                };
                let rank = |bars: i64, changes: i128| {
                    let cash = payout(bars);
                    let least = (0..=bars).find(|&b| payout(b) >= cash).unwrap();
                    // Main score intentionally ignores LMD here. It can
                    // still win on the secondary, fewer changes or reserve.
                    (4_000_i128, cash, 4_000_i64, 0_i64, -changes, bars - least, 0_i128)
                };
                for (current, changes) in (0..=16).flat_map(|bars| [(bars, 1), (bars, 3)]) {
                    let reference = rank(current, changes);
                    for max in 0..=16 {
                        let qualifies = |g| rank(g, 2) > reference;
                        if qualifies(max) {
                            assert_eq!(Some(first_potential_gold(max, qualifies)), (0..=max).find(|&g| qualifies(g)));
                        } else { assert!(!(0..=max).any(qualifies)); }
                    }
                }
            }
        }
    }


    #[test]
    fn room_caps_must_agree_on_one_terminal_recipe() {
        let paths = [Some(vec![8, 0]), Some(vec![0, 8])];
        // Both stationwise minimums are zero, but no single trajectory
        // can use both caps at once. An unvisited station is unrestricted.
        assert_eq!(filter_factory_pairs(&paths, 0b11, 0, 5), 0b10);
        assert_eq!(filter_factory_pairs(&paths, 0b10, 1, 5), 0);
        assert_eq!(filter_factory_pairs(&paths, 0b10, 1, 8), 0b10);
        assert_eq!(filter_factory_pairs(&paths, 0b11, 2, 0), 0b11);
    }

    #[test]
    fn minimum_first_rate_inverts_integer_work_with_and_without_carry() {
        for other in 0..=4 {
            for carry in [0, 19_999, 20_000] {
                for final_work in [0, 19_999, 20_000, 80_000] {
                    let duration = 3000;
                    let need = minimum_opening_rate(4, other, 2, duration, carry, final_work).unwrap();
                    let at = |rate| other + (duration * rate + carry + final_work + duration) / (2*SCALE);
                    assert!(at(need) >= 4);
                    if need > 0 { assert!(at(need-1) < 4); }
                }
            }
        }
        assert_eq!(minimum_opening_rate(4, 0, 1, 0, 0, 0), None);
        assert_eq!(minimum_opening_rate(i64::MAX, 0, i64::MAX, 1, 0, 0), None);
        let absent = Batch { points: 1, output: 0 };
        assert_eq!(ceil_batches(0, absent), Some(0));
        assert_eq!(ceil_batches(1, absent), None);
    }
}
