//! Necessary first-visit roles for very high Gold demand. This is an
//! optimistic packing problem, not a production or staffing simulation.
use super::*;

/// The residual second-visit work required by a first crew tuple. This
/// is an optimistic integer production cover, not a staffed second plan.
#[derive(Clone)]
pub(super) struct GoldBatchNeed {
    pub(super) rooms: [String; 3],
    pub(super) min_rate: [i64; 3],
    pub(super) credit: [i128; 3],
    pub(super) bars: i64,
    pub(super) first_seconds: i64,
    pub(super) unit: i128,
    pub(super) second_room_work: i128,
    pub(super) second_layout_work: i128,
}

impl GoldBatchNeed {
    fn possible(&self, rates: [i64; 3]) -> bool {
        if self.unit <= 0 || self.bars <= 0 || self.first_seconds <= 0 || self.second_room_work < 0
            || self.second_layout_work < 0 || rates.iter().any(|&rate| rate < 0)
        { return true; }
        let mut free = 0;
        let mut seats = 0;
        let mut marginal = Vec::new();
        for (i, rate) in rates.into_iter().enumerate() {
            let first = (i128::from(rate) + 1) * i128::from(self.first_seconds) + self.credit[i];
            if first < 0 { return true; }
            let affordable = first / self.unit;
            let limit = (first + self.second_room_work) / self.unit;
            free += affordable;
            seats += limit;
            if limit > affordable { marginal.push(self.unit - first % self.unit); }
        }
        let required = i128::from(self.bars);
        if seats < required { return false; }
        let mut left = (required - free).max(0);
        marginal.sort_unstable();
        let mut paid = 0;
        for rate in marginal {
            if left == 0 { break; }
            paid += rate;
            left -= 1;
        }
        // After the first partial batch of each station, all remaining
        // units cost the same. The total station cap already lets them fit.
        paid + left * self.unit <= self.second_layout_work
    }
}

#[derive(Clone)]
pub(super) struct GoldRequirement {
    pub(super) controller: i64,
    pub(super) hunters: BTreeSet<i64>,
    pub(super) min_hunters: usize,
    pub(super) first_rate: i64,
    pub(super) first_premium: Option<OpeningPremium>,
    pub(super) production: Option<GoldBatchNeed>,
    historical_first_rates: Option<[i64; 3]>,
    pub(super) production_impossible: bool,
    pub(super) paid_trade_work: Option<[i64; 2]>,
    pub(super) first_trade_factory_footprints: Option<Vec<Vec<i64>>>,
    pub(super) station_roles: Option<BTreeMap<String, BTreeSet<i64>>>,
    pub(super) paid_trade_work_unavailable: Option<&'static str>,
    workers: BTreeMap<i64, (i64, bool)>,
    ranked: [Vec<(i64, i64)>; 2],
    base: i64,
    ordinary: i64,
    hunt: i64,
    hunt_per: i64,
    hunt_cap: i64,
}

#[derive(Clone)]
pub(super) struct OpeningPremium {
    pub(super) holder: i64,
    pub(super) stations: BTreeSet<String>,
    pub(super) cannot_keep_second: BTreeSet<String>,
    pub(super) final_new_required: Option<i64>,
    pub(super) first_new_required: i64,
    pub(super) requires_fresh_boundary_lock: bool,
    pub(super) must_earn_legacy_first: bool,
    pub(super) legacy_coupon_floor: Option<i64>,
    pub(super) busy_manufacturers: BTreeSet<i64>,
}

impl OpeningPremium {
    pub(super) fn repeat_ban(&self, state: &mut PlayerState) -> Option<(i64, String)> {
        self.cannot_keep_second.iter().find(|slot| room_ids(state, slot).contains(&self.holder))
            .map(|slot| (self.holder, slot.clone()))
    }
}


#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct GoldPackingKey {
    room_base: [(i64, usize); 3],
    left: [usize; 3],
    workers: Vec<(i64, bool)>,
}

impl GoldRequirement {
    /// Joint feasibility of all fixed manufacturing prefixes. This is only
    /// a necessary envelope, not identity equivalence in the real solver.
    /// A suffix still has to distribute distinct workers and agree on a
    /// single total hunter count across the three factories.
    pub(super) fn factory_prefixes_can_pack(&self, fixed: &[Vec<i64>; 3]) -> bool {
        self.factory_prefixes_excluding(fixed, None)
    }

    pub(super) fn indispensable_workers(&self) -> BTreeSet<i64> {
        // For this manufacturing-only relaxation anyone outside each
        // category's top nine can be replaced by a distinct, no-slower
        // candidate of the same kind. Only top candidates can be forced.
        let empty: [Vec<i64>; 3] = Default::default();
        self.ranked.iter().flat_map(|group| group.iter().take(9)).filter_map(|&(id, _)| {
            (!self.factory_prefixes_excluding(&empty, Some(id))).then_some(id)
        }).collect()
    }

    fn factory_prefixes_excluding(&self, fixed: &[Vec<i64>; 3], forbid: Option<i64>) -> bool {
        self.packing_key_excluding(fixed, forbid.as_slice()).as_ref().is_none_or(|key| self.packing_can_finish(key))
    }

    /// These necessary ID domains condition the integer shared factory
    /// theorem on each actual candidate in one room; no playable identity
    /// is ever replaced or chosen as another's representative.
    pub(super) fn build_station_roles(&self, pool: &[i64], deadline: Option<std::time::Instant>) -> Option<BTreeMap<String, BTreeSet<i64>>> {
        if self.production_impossible || pool.iter().any(|id| *id > 0 && !self.workers.contains_key(id)) {
            return None;
        }
        let plan = self.production.as_ref()?;
        let mut proved = BTreeMap::new();
        let mut memo = BTreeMap::new();
        let mut fixed: [Vec<i64>; 3] = Default::default();
        for (i, room) in plan.rooms.iter().enumerate() {
            let mut permitted = BTreeSet::new();
            for &id in pool {
                if id == self.controller { continue; }
                if super::expired(deadline) { return None; }
                fixed[i] = vec![id];
                let can_make = self.packing_key(&fixed).is_none_or(|key| {
                    *memo.entry(key.clone()).or_insert_with(|| self.packing_can_finish(&key))
                });
                if can_make { permitted.insert(id); }
            }
            fixed[i].clear();
            proved.insert(room.clone(), permitted);
        }
        (!super::expired(deadline)).then_some(proved)
    }

    /// The memo key describes only this relaxed assignment theorem. It
    /// neither equates live operator identities nor changes canonical seats.
    pub(super) fn packing_key(&self, fixed: &[Vec<i64>; 3]) -> Option<GoldPackingKey> {
        self.packing_key_excluding(fixed, &[])
    }

    pub(super) fn packing_key_excluding(&self, fixed: &[Vec<i64>; 3], forbid: &[i64]) -> Option<GoldPackingKey> {
        let mut room_base = [(0_i64, 0_usize); 3];
        let mut left = [0_usize; 3];
        for (i, current) in fixed.iter().enumerate() {
            left[i] = 3_usize.checked_sub(current.len())?;
            for person in current.iter().filter(|&&id| id > 0) {
                let &(gain, hunter) = self.workers.get(person)?;
                room_base[i].0 = room_base[i].0.saturating_add(gain);
                room_base[i].1 += usize::from(hunter);
            }
        }
        let seats: usize = left.iter().sum();
        let fixed_ids: BTreeSet<_> = fixed.iter().flat_map(|row| row.iter().copied()).filter(|&id| id > 0).collect();
        let mut workers = Vec::new();
        for (kind, ranked) in self.ranked.iter().enumerate() {
            workers.extend(ranked.iter().filter(|&&(id, _)| !forbid.contains(&id) && !fixed_ids.contains(&id)).take(seats)
                .map(|&(_, gain)| (gain, kind != 0)));
        }
        (workers.len() <= u32::BITS as usize).then_some(GoldPackingKey { room_base, left, workers })
    }

    pub(super) fn packing_can_finish(&self, key: &GoldPackingKey) -> bool {
        self.packing_min_hunters(key).is_some()
    }

    fn packing_min_hunters(&self, key: &GoldPackingKey) -> Option<usize> {
        let GoldPackingKey { room_base, left, workers } = key;
        let fixed_hunters = room_base.iter().map(|&(_, h)| h).sum::<usize>();
        let seats = left.iter().sum::<usize>();
        let teams: [Vec<Team>; 3] = left.map(|n| teams_with_capacity(workers, n));
        for total in fixed_hunters.max(self.min_hunters)..=(fixed_hunters + seats).min(self.hunters.len()) {
            let qualified: [Vec<(Team, i64)>; 3] = std::array::from_fn(|room| {
                let (gain, hunters) = room_base[room];
                teams[room].iter().copied().filter_map(|t| {
                    let room_hunters = (hunters + t.hunters) as i64;
                    let hunt = self.hunt_per.saturating_mul(total as i64).saturating_mul(room_hunters).min(self.hunt_cap);
                    let control = self.ordinary.max(self.hunt.saturating_add(hunt));
                    let fresh = self.base.saturating_add(control).saturating_add(gain).saturating_add(t.gain);
                    let rate = self.historical_first_rates.map_or(fresh, |old| old[room].max(fresh));
                    let needed = self.production.as_ref().map_or(self.first_rate, |p| p.min_rate[room]);
                    (rate >= needed).then_some((t, rate))
                }).collect()
            });
            let mut order = [0, 1, 2];
            order.sort_unstable_by_key(|&room| qualified[room].len());
            let [q0, q1, q2] = order.map(|room| qualified[room].as_slice());
            let need = total - fixed_hunters;
            let mut last: [Vec<(Team, i64)>; 4] = Default::default();
            for &(team, rate) in q2 {
                last[team.hunters].push((team, rate));
            }
            for row in &mut last {
                row.sort_unstable_by_key(|&(_, rate)| std::cmp::Reverse(rate));
            }
            for &(a, rate_a) in q0 {
                for &(b, rate_b) in q1 {
                    let hunters = a.hunters + b.hunters;
                    if hunters > need || a.used & b.used != 0 { continue; }
                    let used = a.used | b.used;
                    let Some(row) = last.get(need - hunters) else { continue; };
                    // Once the identities in both other factories and the
                    // hunter count are fixed, more work at this factory can
                    // only lower (never raise) the residual second work.
                    let Some(&(_, rate_c)) = row.iter().find(|&&(c, _)| used & c.used == 0) else { continue; };
                    let mut rates = [0; 3];
                    [rates[order[0]], rates[order[1]], rates[order[2]]] = [rate_a, rate_b, rate_c];
                    if self.production.as_ref().is_none_or(|need| need.possible(rates)) { return Some(total); }
                }
            }
        }
        None
    }


    /// Can any completion of these actual prefix seats attain the required
    /// first rate? The unused seats receive the strongest distinct people
    /// available for each possible hunter count, ignoring all other roles.
    pub(super) fn factory_can_reach(
        &self,
        members: impl IntoIterator<Item = i64>,
        left: usize,
        available: impl Fn(i64) -> bool,
    ) -> bool {
        if left > 3 || self.historical_first_rates.is_some_and(|old| old.iter().any(|&r| r >= self.first_rate)) {
            return true;
        }
        let mut own = 0_i64;
        let mut hunters = 0;
        for id in members.into_iter().filter(|&id| id > 0) {
            let Some(&(rate, hunter)) = self.workers.get(&id) else {
                return true;
            };
            own = own.saturating_add(rate);
            hunters += usize::from(hunter);
        }
        let mut best = [[0_i64; 4]; 2];
        let mut counts = [0_usize; 2];
        for (kind, ranked) in self.ranked.iter().enumerate() {
            for &(_, rate) in ranked.iter().filter(|&&(id, _)| available(id)).take(left) {
                let n = counts[kind] + 1;
                best[kind][n] = best[kind][n - 1].saturating_add(rate);
                counts[kind] = n;
            }
        }
        for extra in 0..=counts[1].min(left) {
            let other = (left - extra).min(counts[0]);
            let gain = self
                .hunt_per
                .saturating_mul(self.hunters.len() as i64)
                .saturating_mul((hunters + extra) as i64)
                .min(self.hunt_cap);
            let room = self
                .base
                .saturating_add(self.ordinary.max(self.hunt.saturating_add(gain)))
                .saturating_add(own)
                .saturating_add(best[0][other])
                .saturating_add(best[1][extra]);
            if room >= self.first_rate {
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Team {
    used: u32,
    hunters: usize,
    gain: i64,
}

fn teams(workers: &[(i64, bool)]) -> Vec<Team> {
    teams_with_capacity(workers, 3)
}

fn teams_with_capacity(workers: &[(i64, bool)], seats: usize) -> Vec<Team> {
    fn expand(workers: &[(i64, bool)], i: usize, left: usize, team: Team, out: &mut Vec<Team>) {
        out.push(team);
        if left == 0 {
            return;
        }
        for j in i..workers.len() {
            let (rate, hunter) = workers[j];
            expand(
                workers,
                j + 1,
                left - 1,
                Team {
                    used: team.used | (1 << j),
                    hunters: team.hunters + usize::from(hunter),
                    gain: team.gain.saturating_add(rate),
                },
                out,
            );
        }
    }
    let mut out = Vec::new();
    expand(
        workers,
        0,
        seats,
        Team {
            used: 0,
            hunters: 0,
            gain: 0,
        },
        &mut out,
    );
    out
}

fn can_pack(teams: &[Team], hunters: Option<usize>) -> bool {
    // Every listed triple of teams represents disjoint positive IDs.
    for (i, a) in teams.iter().enumerate() {
        for (j, b) in teams.iter().enumerate().skip(i) {
            let used = a.used | b.used;
            let count = a.hunters + b.hunters;
            if a.used & b.used != 0 || hunters.is_some_and(|n| count > n) {
                continue;
            }
            if teams[j..]
                .iter()
                .any(|c| c.used & used == 0 && hunters.is_none_or(|n| count + c.hunters == n))
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn necessary(
    bound: &rules::room_speed::GoldCrewBound,
    pool: &[i64],
    rate: i64,
) -> Option<GoldRequirement> {
    if rate <= bound.prior_peak || pool.binary_search(&bound.hunt_holder).is_err() {
        return None;
    }
    let rates: BTreeMap<_, _> = bound
        .workers
        .iter()
        .map(|&(id, value, hunter)| (id, (value, hunter)))
        .collect();
    let mut ordinary = Vec::new();
    let mut nonhunter = Vec::new();
    let mut hunters = Vec::new();
    let mut ids = BTreeSet::new();
    for &id in pool.iter().filter(|&&id| id > 0) {
        let &(value, hunter) = rates.get(&id)?;
        ordinary.push((value, false));
        if id == bound.hunt_holder {
            continue;
        }
        if hunter {
            ids.insert(id);
            hunters.push((value, true));
        } else {
            nonhunter.push((value, false));
        }
    }
    // Nine positions total. Within either category a selected lower-rate
    // worker can be replaced by an unused, no-slower top-nine worker.
    let clip = |w: &mut Vec<(i64, bool)>| {
        w.sort_unstable_by_key(|&(rate, _)| std::cmp::Reverse(rate));
        w.truncate(9);
    };
    clip(&mut ordinary);
    let base = bound.base.saturating_add(bound.ordinary_control);
    let ordinary: Vec<_> = teams(&ordinary)
        .into_iter()
        .filter(|t| base.saturating_add(t.gain) >= rate)
        .collect();
    if can_pack(&ordinary, None) {
        return None;
    }
    clip(&mut hunters);
    clip(&mut nonhunter);
    nonhunter.extend(hunters);
    let hunt_teams = teams(&nonhunter);
    let viable = (0..=ids.len().min(9)).find(|&count| {
        let qualifying: Vec<_> = hunt_teams
            .iter()
            .copied()
            .filter(|t| {
                let local = bound
                    .hunt_per
                    .saturating_mul(count as i64)
                    .saturating_mul(t.hunters as i64)
                    .min(bound.hunt_cap);
                let controller = bound
                    .ordinary_control
                    .max(bound.hunt_control.saturating_add(local));
                bound.base.saturating_add(controller).saturating_add(t.gain) >= rate
            })
            .collect();
        can_pack(&qualifying, Some(count))
    })?;
    let mut ranked: [Vec<(i64, i64)>; 2] = [Vec::new(), Vec::new()];
    for &id in pool.iter().filter(|&&id| id > 0 && id != bound.hunt_holder) {
        let &(r, hunter) = rates.get(&id)?;
        ranked[usize::from(hunter)].push((id, r));
    }
    for list in &mut ranked {
        list.sort_unstable_by_key(|&(id, value)| (std::cmp::Reverse(value), id));
        // Keep the tail; testing a worker reserved for another role must
        // admit a same-category replacement below the unfiltered top nine.
    }
    Some(GoldRequirement {
        controller: bound.hunt_holder,
        hunters: ids,
        min_hunters: viable,
        first_rate: rate,
        first_premium: None,
        production: None, historical_first_rates: None,
        production_impossible: false, paid_trade_work: None, paid_trade_work_unavailable: None, first_trade_factory_footprints: None, station_roles: None,
        workers: rates,
        ranked,
        base: bound.base,
        ordinary: bound.ordinary_control,
        hunt: bound.hunt_control,
        hunt_per: bound.hunt_per,
        hunt_cap: bound.hunt_cap,
    })
}


/// As in necessary(), the caller's GoldCrewBound has excluded an initial
/// hunt holder in control and hunters initially in factories. Canonical
/// whole-room assignment then cannot create an unrecorded temporary hunt
/// crew while the eventual ordinary-only block is taking effect.
pub(super) fn necessary_from_joint_batches(
    bound: &rules::room_speed::GoldCrewBound,
    pool: &[i64],
    rate: i64,
    production: GoldBatchNeed,
    history: [i64; 3],
) -> Option<GoldRequirement> {
    if pool.binary_search(&bound.hunt_holder).is_err() || history.iter().any(|&h| h < 0) {
        return None;
    }
    let workers: BTreeMap<_, _> = bound.workers.iter()
        .map(|&(id, value, hunter)| (id, (value, hunter))).collect();
    let mut ordinary = Vec::new();
    let mut hunters = BTreeSet::new();
    let mut ranked: [Vec<(i64, i64)>; 2] = Default::default();
    for &id in pool.iter().filter(|&&id| id > 0) {
        let &(gain, hunter) = workers.get(&id)?;
        if gain < 0 { return None; }
        ordinary.push((gain, false));
        if id != bound.hunt_holder {
            if hunter { hunters.insert(id); }
            ranked[usize::from(hunter)].push((id, gain));
        }
    }
    ordinary.sort_unstable_by_key(|&(gain, _)| std::cmp::Reverse(gain));
    ordinary.truncate(9);
    let mut ordinary_teams = teams(&ordinary);
    ordinary_teams.sort_unstable_by_key(|team| std::cmp::Reverse(team.gain));
    let base = bound.base.saturating_add(bound.ordinary_control);
    let crew_rate = |room: usize, t: Team| history[room].max(base.saturating_add(t.gain));
    // With no hunt controller, still grant each station its full safe
    // retained rate. The ordinary profile lets *any* operator work. If
    // no three disjoint relaxed crews can meet the joint two-period batch
    // target, merely attaining the weaker individual floors is irrelevant.
    for &a in &ordinary_teams {
        let ra = crew_rate(0, a);
        if ra < production.min_rate[0] { continue; }
        for &b in &ordinary_teams {
            let rb = crew_rate(1, b);
            if rb < production.min_rate[1] || a.used & b.used != 0 { continue; }
            let Some(c) = ordinary_teams.iter().copied().find(|t| t.used & (a.used | b.used) == 0) else { continue; };
            let rc = crew_rate(2, c);
            if rc >= production.min_rate[2] && production.possible([ra, rb, rc]) { return None; }
        }
    }
    for list in &mut ranked { list.sort_unstable_by_key(|&(_, value)| std::cmp::Reverse(value)); }
    let mut result = GoldRequirement {
        controller: bound.hunt_holder,
        hunters,
        min_hunters: 0,
        first_rate: rate,
        first_premium: None,
        production: Some(production),
        historical_first_rates: Some(history),
        production_impossible: false,
        paid_trade_work: None,
        paid_trade_work_unavailable: None,
        first_trade_factory_footprints: None,
        station_roles: None,
        workers,
        ranked,
        base: bound.base,
        ordinary: bound.ordinary_control,
        hunt: bound.hunt_control,
        hunt_per: bound.hunt_per,
        hunt_cap: bound.hunt_cap,
    };
    let empty: [Vec<i64>; 3] = Default::default();
    let key = result.packing_key(&empty)?;
    if let Some(minimum) = result.packing_min_hunters(&key) { result.min_hunters = minimum; }
    else { result.production_impossible = true; }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::{necessary, rules};

    #[test]
    fn only_the_actual_first_trade_station_can_forbid_a_repeat() {
        let prem = super::OpeningPremium {
            holder: 11,
            stations: ["late".into(), "fast".into()].into(),
            final_new_required: None,
            first_new_required: 0, requires_fresh_boundary_lock: false, must_earn_legacy_first: false, legacy_coupon_floor: None, busy_manufacturers: [5].into(),
            cannot_keep_second: ["late".into()].into(),
        };
        let mut state = super::PlayerState::from_save_str(r#"{"building":{"roomSlots":{
            "late":{"charInstIds":[5,11]},"fast":{"charInstIds":[]}
        }}}"#).unwrap();
        assert_eq!(prem.repeat_ban(&mut state), Some((11, "late".into())));
        state.set_value(&["building","roomSlots","late","charInstIds"], serde_json::json!([5])).unwrap();
        state.set_value(&["building","roomSlots","fast","charInstIds"], serde_json::json!([11])).unwrap();
        assert_eq!(prem.repeat_ban(&mut state), None);
    }

    #[test]
    fn integer_gold_residual_is_exact_and_monotone_in_the_last_rate() {
        for unit in 2_i128..=5 {
            for station in 0_i128..=4 {
                for budget in 0_i128..=3 * station {
                    for bars in 1_i64..=9 {
                        let need = super::GoldBatchNeed { rooms: ["a".into(),"b".into(),"c".into()],
                            min_rate: [0;3], credit: [1,0,2], bars, first_seconds: 1, unit,
                            second_room_work: station, second_layout_work: budget };
                        for a in 0_i64..=5 {
                            for b in 0_i64..=5 {
                                let mut before = false;
                                for c in 0_i64..=5 {
                                    let first = [a,b,c].map(|r| i128::from(r + 1));
                                    let work = [first[0] + 1, first[1], first[2] + 2];
                                    let brute = (0..=i128::from(bars)).any(|i| (0..=i128::from(bars)-i).any(|j| {
                                        let jobs = [i, j, i128::from(bars)-i-j];
                                        let required = std::array::from_fn::<_,3,_>(|k| (jobs[k]*unit-work[k]).max(0));
                                        required.iter().all(|&left| left <= station) && required.iter().sum::<i128>() <= budget
                                    }));
                                    let result = need.possible([a,b,c]);
                                    assert_eq!(result, brute);
                                    assert!(!before || result);
                                    before = result;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]    fn necessary_factory_id_domains_fail_open_for_unknown_profiles() {
        use super::{GoldRequirement, GoldBatchNeed, BTreeMap, BTreeSet};
        let workers: BTreeMap<_, _> = (1..=10).map(|i| (i, (if i == 10 { 0 } else { 3 }, false))).collect();
        let ranked: Vec<_> = workers.iter().map(|(&i, &(gain, _))| (i, gain)).collect();
        let req = GoldRequirement {
            controller: 99, hunters: Default::default(), min_hunters: 0, first_rate: 9,
            first_premium: None, historical_first_rates: None, production: Some(GoldBatchNeed { rooms: ["a".into(), "b".into(), "c".into()],
                min_rate: [9; 3], credit: [0; 3], bars: 1, first_seconds: 1, unit: 1,
                second_room_work: 0, second_layout_work: 0 }),
            production_impossible: false, paid_trade_work: None, paid_trade_work_unavailable: None,
            first_trade_factory_footprints: None, station_roles: None, workers, ranked: [ranked, vec![]],
            base: 0, ordinary: 0, hunt: 0, hunt_per: 0, hunt_cap: 0,
        };
        let mut pool: Vec<_> = std::iter::once(-1).chain(1..=10).collect();
        let allowed = req.build_station_roles(&pool, None).unwrap();
        let all_but_weak: BTreeSet<_> = (1..=9).collect();
        assert_eq!(allowed.len(), 3);
        assert!(allowed.values().all(|domain| domain == &all_but_weak));
        let empty: [Vec<i64>;3] = Default::default();
        assert!(req.packing_can_finish(&req.packing_key_excluding(&empty, &[10]).unwrap()));
        assert!(!req.packing_can_finish(&req.packing_key_excluding(&empty, &[1, 2]).unwrap()));
        assert!(req.build_station_roles(&pool, Some(std::time::Instant::now())).is_none());
        pool.push(77);
        assert!(req.build_station_roles(&pool, None).is_none());
    }

    #[test]
    fn packing_signature_matches_equal_profiles_without_using_instance_order() {
        use super::{GoldRequirement, BTreeMap};
        let workers: BTreeMap<_, _> = [(10, (4, false)), (20, (4, false)), (30, (4, true)),
            (40, (3, false)), (50, (3, false)), (60, (3, false))]
            .into_iter().collect();
        let req = GoldRequirement {
            controller: 99, hunters: [30].into_iter().collect(), min_hunters: 0, first_rate: 6,
            first_premium: None, production: None, historical_first_rates: None, production_impossible: false, paid_trade_work: None, paid_trade_work_unavailable: None, first_trade_factory_footprints: None, station_roles: None, workers,
            ranked: [vec![(10, 4), (20, 4), (40, 3), (50, 3), (60, 3)], vec![(30, 4)]],
            base: 0, ordinary: 0, hunt: 0, hunt_per: 1, hunt_cap: 10,
        };
        let left = req.packing_key(&[vec![10], vec![], vec![]]).unwrap();
        let equal = req.packing_key(&[vec![20], vec![], vec![]]).unwrap();
        let other_role = req.packing_key(&[vec![30], vec![], vec![]]).unwrap();
        assert!(left == equal);
        assert!(left != other_role);
        assert_eq!(req.packing_can_finish(&left), req.packing_can_finish(&equal));
        assert!(req.packing_key(&[vec![10, -1], vec![], vec![]]).unwrap() != left);
    }


    #[test]
    fn jointly_reachable_factories_cannot_borrow_the_same_free_worker() {
        use super::{GoldRequirement, BTreeMap};
        let workers: BTreeMap<_, _> = [(1, 3), (2, 3), (3, 3), (4, 9), (5, 1), (6, 1), (7, 1), (8, 1)]
            .into_iter().map(|(id, v)| (id, (v, false))).collect();
        let mut ranked: Vec<_> = workers.iter().map(|(&id, &(rate, _))| (id, rate)).collect();
        ranked.sort_unstable_by_key(|&(_, rate)| std::cmp::Reverse(rate));
        let mut req = GoldRequirement {
            controller: 99, hunters: Default::default(), min_hunters: 0, first_rate: 9,
            first_premium: None, production: None, historical_first_rates: None, production_impossible: false, paid_trade_work: None, paid_trade_work_unavailable: None, first_trade_factory_footprints: None, station_roles: None, workers, ranked: [ranked, vec![]],
            base: 0, ordinary: 0, hunt: 0, hunt_per: 0, hunt_cap: 0,
        };
        assert!(req.factory_can_reach([], 3, |id| id > 3));
        assert!(!req.factory_prefixes_can_pack(&[vec![1, 2, 3], vec![], vec![]]));
        req.workers.insert(9, (9, false));
        req.ranked[0].insert(0, (9, 9));
        assert!(req.factory_prefixes_can_pack(&[vec![1, 2, 3], vec![], vec![]]));
        assert!(!req.factory_prefixes_can_pack(&[vec![-1, 2, 3], vec![], vec![]]));
    }

    #[test]
    fn joint_prefix_keeps_ninth_rank_when_eight_better_people_are_fixed() {
        use super::{GoldRequirement, BTreeMap};
        let workers: BTreeMap<_, _> = (1..=12).map(|id| (id, (20 - id, false))).collect();
        let req = GoldRequirement {
            controller: 99, hunters: Default::default(), min_hunters: 0, first_rate: 36,
            first_premium: None, production: None, historical_first_rates: None, production_impossible: false, paid_trade_work: None, paid_trade_work_unavailable: None, first_trade_factory_footprints: None, station_roles: None, workers, ranked: [(1..=9).map(|id| (id, 20 - id)).collect(), vec![]],
            base: 0, ordinary: 0, hunt: 0, hunt_per: 0, hunt_cap: 0,
        };
        assert!(req.factory_prefixes_can_pack(&[vec![1, 2, 3], vec![4, 5, 6], vec![7, 8]]));
        let mut stricter = req;
        stricter.first_rate = 37;
        assert!(!stricter.factory_prefixes_can_pack(&[vec![1, 2, 3], vec![4, 5, 6], vec![7, 8]]));
    }


    #[test]
    fn fractional_first_work_must_fit_the_second_visit_shared_capacity() {
        use super::GoldBatchNeed;
        let mut need = GoldBatchNeed {
            rooms: ["a".into(), "b".into(), "c".into()], min_rate: [0; 3],
            credit: [0; 3], bars: 4, first_seconds: 1, unit: 10,
            second_room_work: 11, second_layout_work: 12,
        };
        assert!(!need.possible([8; 3]));
        need.second_layout_work = 13;
        assert!(need.possible([8; 3]));
        for rate_a in 0..=9 {
            for rate_b in 0..=9 {
                for rate_c in 0..=9 {
                    for total in 0..=25 {
                        need.second_layout_work = total;
                        let rates = [rate_a, rate_b, rate_c];
                        let brute = (0..=4).any(|a| (0..=4-a).any(|b| {
                            let job = [a, b, 4 - a - b];
                            let cost = std::array::from_fn::<_, 3, _>(|i|
                                (i128::from(job[i]) * need.unit - i128::from(rates[i] + 1)).max(0));
                            cost.iter().all(|&work| work <= need.second_room_work)
                                && cost.iter().sum::<i128>() <= total
                        }));
                        assert_eq!(need.possible(rates), brute);
                    }
                }
            }
        }
    }


    #[test]
    fn only_unreplaceable_makers_are_reserved_from_trade() {
        use super::{GoldRequirement, BTreeMap};
        let workers: BTreeMap<_, _> = (1..=12).map(|id| (id, (if id <= 3 { 9 } else { 1 }, false))).collect();
        let ranked = workers.iter().map(|(&id, &(rate, _))| (id, rate)).collect::<Vec<_>>();
        let mut req = GoldRequirement {
            controller: 99, hunters: Default::default(), min_hunters: 0, first_rate: 9,
            first_premium: None, production: None, historical_first_rates: None, production_impossible: false, paid_trade_work: None, paid_trade_work_unavailable: None, first_trade_factory_footprints: None, station_roles: None, workers, ranked: [ranked, vec![]],
            base: 0, ordinary: 0, hunt: 0, hunt_per: 0, hunt_cap: 0,
        };
        assert_eq!(req.indispensable_workers(), [1, 2, 3].into_iter().collect());
        req.workers.insert(12, (9, false));
        req.ranked[0].retain(|&(id, _)| id != 12);
        req.ranked[0].insert(0, (12, 9));
        assert!(req.indispensable_workers().is_empty());
    }


    #[test]
    fn distinct_gold_crews_require_the_controller_and_four_hunters() {
        let ordinary = [4501, 4001, 4001, 4001, 3501, 3001, 3001, 3001, 3001];
        let mut workers: Vec<_> = ordinary
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as i64 + 1, v, false))
            .collect();
        workers.extend((10..=14).map(|id| (id, 1, true)));
        let bound = rules::room_speed::GoldCrewBound {
            prior_peak: 20604,
            base: 10300,
            ordinary_control: 800,
            hunt_control: 701,
            hunt_per: 1000,
            hunt_cap: 9000,
            hunt_holder: 14,
            workers,
        };
        let pool = [-1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
        let needed = necessary(&bound, &pool, 21879).unwrap();
        assert_eq!(needed.controller, 14);
        assert_eq!(needed.min_hunters, 4);
        assert_eq!(
            needed.hunters.iter().copied().collect::<Vec<_>>(),
            vec![10, 11, 12, 13]
        );
        assert!(!needed.factory_can_reach([6, 8, 9], 0, |_| true));
        assert!(needed.factory_can_reach([5, 10, 11], 0, |_| true));
        assert!(necessary(&bound, &pool, 20604).is_none());
    }
    #[test]
    fn joint_integer_batch_target_can_force_control_when_all_local_floors_pass() {
        let bound = rules::room_speed::GoldCrewBound {
            prior_peak: 0, base: 0, ordinary_control: 0, hunt_control: 0,
            hunt_per: 1, hunt_cap: 5, hunt_holder: 1,
            workers: (1..=13).map(|i| (i, 1, (2..=4).contains(&i))).collect(),
        };
        let pool = (1..=13).collect::<Vec<_>>();
        let production = super::GoldBatchNeed {
            rooms: ["a","b","c"].map(str::to_owned), min_rate: [1;3], credit: [0;3],
            bars: 13, first_seconds: 1, unit: 1, second_room_work: 0, second_layout_work: 0,
        };
        assert!(necessary(&bound, &pool, 1).is_none());
        let found = super::necessary_from_joint_batches(&bound, &pool, 1, production.clone(), [0;3]).unwrap();
        assert_eq!(found.controller, 1);
        assert_eq!(found.min_hunters, 1);
        assert!(!found.production_impossible);
        assert!(super::necessary_from_joint_batches(&bound, &pool, 1, production, [6,0,0]).is_none());
    }

}
