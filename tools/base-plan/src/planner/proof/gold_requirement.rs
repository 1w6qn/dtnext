//! 赤金需求只给出首班排班的必要条件。
use super::*;

/// 首班给定后，末班仍须覆盖的最少生产量。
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
        if self.unit <= 0
            || self.bars <= 0
            || self.first_seconds <= 0
            || self.second_room_work < 0
            || self.second_layout_work < 0
            || rates.iter().any(|&rate| rate < 0)
        {
            return true;
        }
        let mut free = 0;
        let mut seats = 0;
        let mut marginal = Vec::new();
        for (i, rate) in rates.into_iter().enumerate() {
            let first =
                (i128::from(rate) + 1) * i128::from(self.first_seconds) + self.credit[i];
            if first < 0 {
                return true;
            }
            let affordable = first / self.unit;
            let limit = (first + self.second_room_work) / self.unit;
            free += affordable;
            seats += limit;
            if limit > affordable {
                marginal.push(self.unit - first % self.unit);
            }
        }
        let required = i128::from(self.bars);
        if seats < required {
            return false;
        }
        let mut left = (required - free).max(0);
        marginal.sort_unstable();
        let mut paid = 0;
        for rate in marginal {
            if left == 0 {
                break;
            }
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
        self.cannot_keep_second
            .iter()
            .find(|slot| room_ids(state, slot).contains(&self.holder))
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
    /// 三个制造站的剩余席位须分配不同干员，并共用同一个猎人总数。
    pub(super) fn factory_prefixes_can_pack(&self, fixed: &[Vec<i64>; 3]) -> bool {
        self.factory_prefixes_excluding(fixed, None)
    }

    pub(super) fn indispensable_workers(&self) -> BTreeSet<i64> {
        // 共九个席位，同类排名九名以外的干员总有未被占用且不更慢的候补。
        let empty: [Vec<i64>; 3] = Default::default();
        self.ranked
            .iter()
            .flat_map(|group| group.iter().take(9))
            .filter_map(|&(id, _)| {
                (!self.factory_prefixes_excluding(&empty, Some(id))).then_some(id)
            })
            .collect()
    }

    fn factory_prefixes_excluding(&self, fixed: &[Vec<i64>; 3], forbid: Option<i64>) -> bool {
        self.packing_key_excluding(fixed, forbid.as_slice())
            .as_ref()
            .is_none_or(|key| self.packing_can_finish(key))
    }

    /// 逐个固定候选干员，只排除无法满足联合产量的站位。
    pub(super) fn build_station_roles(
        &self,
        pool: &[i64],
        deadline: Option<std::time::Instant>,
    ) -> Option<BTreeMap<String, BTreeSet<i64>>> {
        if self.production_impossible
            || pool
                .iter()
                .any(|id| *id > 0 && !self.workers.contains_key(id))
        {
            return None;
        }
        let plan = self.production.as_ref()?;
        let mut proved = BTreeMap::new();
        let mut memo = BTreeMap::new();
        let mut fixed: [Vec<i64>; 3] = Default::default();
        for (i, room) in plan.rooms.iter().enumerate() {
            let mut permitted = BTreeSet::new();
            for &id in pool {
                if id == self.controller {
                    continue;
                }
                if super::expired(deadline) {
                    return None;
                }
                fixed[i] = vec![id];
                let can_make = self.packing_key(&fixed).is_none_or(|key| {
                    *memo
                        .entry(key.clone())
                        .or_insert_with(|| self.packing_can_finish(&key))
                });
                if can_make {
                    permitted.insert(id);
                }
            }
            fixed[i].clear();
            proved.insert(room.clone(), permitted);
        }
        (!super::expired(deadline)).then_some(proved)
    }

    /// 该键只用于松弛问题，不能据此合并实际干员或座位。
    pub(super) fn packing_key(&self, fixed: &[Vec<i64>; 3]) -> Option<GoldPackingKey> {
        self.packing_key_excluding(fixed, &[])
    }

    pub(super) fn packing_key_excluding(
        &self,
        fixed: &[Vec<i64>; 3],
        forbid: &[i64],
    ) -> Option<GoldPackingKey> {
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
        let fixed_ids: BTreeSet<_> = fixed
            .iter()
            .flat_map(|row| row.iter().copied())
            .filter(|&id| id > 0)
            .collect();
        let mut workers = Vec::new();
        for (kind, ranked) in self.ranked.iter().enumerate() {
            workers.extend(
                ranked
                    .iter()
                    .filter(|&&(id, _)| !forbid.contains(&id) && !fixed_ids.contains(&id))
                    .take(seats)
                    .map(|&(_, gain)| (gain, kind != 0)),
            );
        }
        (workers.len() <= u32::BITS as usize).then_some(GoldPackingKey {
            room_base,
            left,
            workers,
        })
    }

    pub(super) fn packing_can_finish(&self, key: &GoldPackingKey) -> bool {
        self.packing_min_hunters(key).is_some()
    }

    fn controlled_base(&self, total_hunters: usize, room_hunters: usize) -> i64 {
        let gain = self
            .hunt_per
            .saturating_mul(total_hunters as i64)
            .saturating_mul(room_hunters as i64)
            .min(self.hunt_cap);
        self.base
            .saturating_add(self.ordinary.max(self.hunt.saturating_add(gain)))
    }

    fn packing_min_hunters(&self, key: &GoldPackingKey) -> Option<usize> {
        let GoldPackingKey {
            room_base,
            left,
            workers,
        } = key;
        let fixed_hunters = room_base.iter().map(|&(_, h)| h).sum::<usize>();
        let seats = left.iter().sum::<usize>();
        let teams: [Vec<Team>; 3] = left.map(|n| teams_with_capacity(workers, n));
        for total in fixed_hunters.max(self.min_hunters)
            ..=(fixed_hunters + seats).min(self.hunters.len())
        {
            let qualified: [Vec<(Team, i64)>; 3] = std::array::from_fn(|room| {
                let (gain, hunters) = room_base[room];
                teams[room]
                    .iter()
                    .copied()
                    .filter_map(|t| {
                        let fresh = self
                            .controlled_base(total, hunters + t.hunters)
                            .saturating_add(gain)
                            .saturating_add(t.gain);
                        let rate = self
                            .historical_first_rates
                            .map_or(fresh, |old| old[room].max(fresh));
                        let needed = self
                            .production
                            .as_ref()
                            .map_or(self.first_rate, |p| p.min_rate[room]);
                        (rate >= needed).then_some((t, rate))
                    })
                    .collect()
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
                    if hunters > need || a.used & b.used != 0 {
                        continue;
                    }
                    let used = a.used | b.used;
                    let Some(row) = last.get(need - hunters) else {
                        continue;
                    };
                    // 其余两站和猎人数确定后，增加本站工时不会提高末班需求。
                    let Some(&(_, rate_c)) = row.iter().find(|&&(c, _)| used & c.used == 0)
                    else {
                        continue;
                    };
                    let mut rates = [0; 3];
                    [rates[order[0]], rates[order[1]], rates[order[2]]] =
                        [rate_a, rate_b, rate_c];
                    if self
                        .production
                        .as_ref()
                        .is_none_or(|need| need.possible(rates))
                    {
                        return Some(total);
                    }
                }
            }
        }
        None
    }

    /// 按猎人人数分别选出最快的不同干员，忽略他们在其他岗位的职责。
    pub(super) fn factory_can_reach(
        &self,
        members: impl IntoIterator<Item = i64>,
        left: usize,
        available: impl Fn(i64) -> bool,
    ) -> bool {
        if left > 3
            || self
                .historical_first_rates
                .is_some_and(|old| old.iter().any(|&r| r >= self.first_rate))
        {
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
            let room = self
                .controlled_base(self.hunters.len(), hunters + extra)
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

fn can_pack_three_disjoint_teams(teams: &[Team], hunters: Option<usize>) -> bool {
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

fn crew_profiles(
    bound: &rules::room::speed::GoldCrewBound,
    pool: &[i64],
    first_rate: i64,
) -> Option<(GoldRequirement, Vec<(i64, bool)>)> {
    if pool.binary_search(&bound.hunt_holder).is_err() {
        return None;
    }
    let workers: BTreeMap<_, _> = bound
        .workers
        .iter()
        .map(|&(id, value, hunter)| (id, (value, hunter)))
        .collect();
    let mut ordinary = Vec::new();
    let mut hunters = BTreeSet::new();
    let mut ranked: [Vec<(i64, i64)>; 2] = Default::default();
    for &id in pool.iter().filter(|&&id| id > 0) {
        let &(gain, hunter) = workers.get(&id)?;
        ordinary.push((gain, false));
        if id != bound.hunt_holder {
            if hunter {
                hunters.insert(id);
            }
            ranked[usize::from(hunter)].push((id, gain));
        }
    }
    let requirement = GoldRequirement {
        controller: bound.hunt_holder,
        hunters,
        min_hunters: 0,
        first_rate,
        first_premium: None,
        production: None,
        historical_first_rates: None,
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
    Some((requirement, ordinary))
}

fn ordinary_teams(mut workers: Vec<(i64, bool)>) -> Vec<Team> {
    // 不启用猎人中控时，所有干员可互相替代，九个岗位只需保留前九名。
    workers.sort_unstable_by_key(|&(gain, _)| std::cmp::Reverse(gain));
    workers.truncate(9);
    teams(&workers)
}

pub(super) fn necessary(
    bound: &rules::room::speed::GoldCrewBound,
    pool: &[i64],
    rate: i64,
) -> Option<GoldRequirement> {
    if rate <= bound.prior_peak {
        return None;
    }
    let (mut result, workers) = crew_profiles(bound, pool, rate)?;
    let base = bound.base.saturating_add(bound.ordinary_control);
    let mut ordinary = ordinary_teams(workers);
    ordinary.retain(|t| base.saturating_add(t.gain) >= rate);
    if can_pack_three_disjoint_teams(&ordinary, None) {
        return None;
    }
    // 排除其他岗位的预留干员后，可能需要原排名九名以外的替补。
    for list in &mut result.ranked {
        list.sort_unstable_by_key(|&(id, value)| (std::cmp::Reverse(value), id));
    }
    let hunt_teams = teams(&result.packing_key(&Default::default())?.workers);
    result.min_hunters = (0..=result.hunters.len().min(9)).find(|&count| {
        let qualifying: Vec<_> = hunt_teams
            .iter()
            .copied()
            .filter(|t| result.controlled_base(count, t.hunters).saturating_add(t.gain) >= rate)
            .collect();
        can_pack_three_disjoint_teams(&qualifying, Some(count))
    })?;
    Some(result)
}

/// As in necessary(), the caller's GoldCrewBound has excluded an initial
/// hunt holder in control and hunters initially in factories. Canonical
/// whole-room assignment then cannot create an unrecorded temporary hunt
/// crew while the eventual ordinary-only block is taking effect.
pub(super) fn necessary_from_joint_batches(
    bound: &rules::room::speed::GoldCrewBound,
    pool: &[i64],
    rate: i64,
    production: GoldBatchNeed,
    history: [i64; 3],
) -> Option<GoldRequirement> {
    if history.iter().any(|&h| h < 0) {
        return None;
    }
    let (mut result, workers) = crew_profiles(bound, pool, rate)?;
    if workers.iter().any(|&(gain, _)| gain < 0) {
        return None;
    }
    let mut ordinary = ordinary_teams(workers);
    ordinary.sort_unstable_by_key(|team| std::cmp::Reverse(team.gain));
    let base = bound.base.saturating_add(bound.ordinary_control);
    let crew_rate = |room: usize, t: Team| history[room].max(base.saturating_add(t.gain));
    // With no hunt controller, still grant each station its full safe
    // retained rate. The ordinary profile lets *any* operator work. If
    // no three disjoint relaxed crews can meet the joint two-period batch
    // target, merely attaining the weaker individual floors is irrelevant.
    for &a in &ordinary {
        let ra = crew_rate(0, a);
        if ra < production.min_rate[0] {
            continue;
        }
        for &b in &ordinary {
            let rb = crew_rate(1, b);
            if rb < production.min_rate[1] || a.used & b.used != 0 {
                continue;
            }
            let Some(c) = ordinary
                .iter()
                .copied()
                .find(|t| t.used & (a.used | b.used) == 0)
            else {
                continue;
            };
            let rc = crew_rate(2, c);
            if rc >= production.min_rate[2] && production.possible([ra, rb, rc]) {
                return None;
            }
        }
    }
    for list in &mut result.ranked {
        list.sort_unstable_by_key(|&(_, value)| std::cmp::Reverse(value));
    }
    result.production = Some(production);
    result.historical_first_rates = Some(history);
    let empty: [Vec<i64>; 3] = Default::default();
    let key = result.packing_key(&empty)?;
    if let Some(minimum) = result.packing_min_hunters(&key) {
        result.min_hunters = minimum;
    } else {
        result.production_impossible = true;
    }
    Some(result)
}
