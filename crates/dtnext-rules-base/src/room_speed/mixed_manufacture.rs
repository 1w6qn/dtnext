use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

fn product_index(gold_mask: usize, room: usize) -> usize {
    usize::from(gold_mask & (1 << room) == 0)
}

pub(super) struct TimedProfiles {
    ids: Vec<i64>,
    rates: Vec<[i64; 3]>,
    base: [i64; 3],
    matched: Mutex<BTreeMap<(usize, Vec<[i128; 3]>), i128>>,
}

pub(super) fn timed_profiles(
    gold: &BTreeMap<i64, i64>,
    exp: &BTreeMap<i64, i64>,
    any: &BTreeMap<i64, i64>,
    base: [i64; 3],
) -> Option<Arc<TimedProfiles>> {
    if gold.is_empty()
        || gold.len() != exp.len()
        || gold.len() != any.len()
        || base.iter().any(|&v| v < 0)
    {
        return None;
    }
    let mut rates = Vec::with_capacity(gold.len());
    for (&id, &g) in gold {
        let row = [g, *exp.get(&id)?, *any.get(&id)?];
        if row.iter().any(|&v| v < 0) {
            return None;
        }
        rates.push(row);
    }
    Some(Arc::new(TimedProfiles {
        ids: gold.keys().copied().collect(),
        rates,
        base,
        matched: Mutex::new(BTreeMap::new()),
    }))
}

impl TimedProfiles {
    fn unique_team_pay(&self, seats: usize, mut cohorts: Vec<[i128; 3]>) -> Option<i128> {
        if cohorts.is_empty() {
            return Some(0);
        }
        cohorts.sort_unstable();
        let key = (seats, cohorts);
        if let Some(v) = self.matched.lock().ok()?.get(&key).copied() {
            return Some(v);
        }
        let cohorts = &key.1;
        let radix = seats + 1;
        let size = radix.checked_pow(cohorts.len() as u32)?;
        let strides = (0..cohorts.len())
            .map(|i| radix.pow(i as u32))
            .collect::<Vec<_>>();
        let pay = |rates: &[i64; 3], coefficients: &[i128; 3]| -> Option<i128> {
            rates
                .iter()
                .zip(coefficients)
                .try_fold(0_i128, |total, (&rate, &coefficient)| {
                    total.checked_add(i128::from(rate).checked_mul(coefficient)?)
                })
        };
        let mut dp = vec![-1_i128; size];
        dp[0] = 0;
        let mut values = vec![0; cohorts.len()];
        let free = (0..size)
            .map(|state| {
                strides.iter().enumerate().fold(0_u32, |mask, (i, stride)| {
                    mask | (u32::from((state / stride) % radix < seats) << i)
                })
            })
            .collect::<Vec<_>>();
        for row in &self.rates {
            for (out, w) in values.iter_mut().zip(cohorts) {
                *out = pay(row, w)?;
            }
            for state in (0..size).rev() {
                if dp[state] < 0 {
                    continue;
                }
                let mut choices = free[state];
                while choices != 0 {
                    let j = choices.trailing_zeros() as usize;
                    choices &= choices - 1;
                    let next = state + strides[j];
                    dp[next] = dp[next].max(dp[state].checked_add(values[j])?);
                }
            }
        }
        let v = cohorts.iter().try_fold(dp.into_iter().max()?, |total, w| {
            total.checked_add(pay(&self.base, w)?)
        })?;
        let mut cache = self.matched.lock().ok()?;
        if cache.len() < 4096 {
            cache.insert(key, v);
        }
        Some(v)
    }
}

/// 历史速率可以独立保留，只有同期重新排班的房间才争用干员。
pub struct MixedManufactureRate {
    pub weights: [i64; 2],
    seats: usize,
    rates: Vec<Vec<i64>>,
    timed: Option<Arc<TimedProfiles>>,
}

impl MixedManufactureRate {
    pub(super) fn set_timed_profiles(&mut self, profiles: Option<Arc<TimedProfiles>>) {
        self.timed = profiles;
    }

    /// 既定配方和班组的速率上界含中枢与跨房间的增益。
    pub fn product_roster_peak(&self, gold: bool, members: &[i64]) -> Option<i64> {
        let profile = self.timed.as_ref()?;
        let kind = usize::from(!gold);
        if members.len() > self.seats {
            return None;
        }
        members
            .iter()
            .filter(|&&id| id > 0)
            .try_fold(profile.base[kind], |sum, id| {
                let rank = profile.ids.binary_search(id).ok()?;
                sum.checked_add(profile.rates[rank][kind])
            })
    }

    /// 保留速率不足的房间须能同时配出互斥班组。总席位为 N 时，每种产品只需
    /// 前 N 名干员，其他席位最多占用其中 N-1 人，余下人选可替换排名更低的干员。
    pub fn opening_floors_possible(
        &self,
        gold: usize,
        old: &[i64],
        floors: &[i64],
    ) -> Option<bool> {
        let timed = self.timed.as_ref()?;
        let n = old.len();
        if !(1..=3).contains(&n)
            || floors.len() != n
            || gold >= 1 << n
            || old.iter().chain(floors).any(|&r| r < 0)
        {
            return None;
        }
        let needs = old
            .iter()
            .zip(floors)
            .enumerate()
            .filter_map(|(i, (&old, &need))| {
                let kind = product_index(gold, i);
                (old < need).then_some((kind, need - timed.base[kind]))
            })
            .filter(|&(_, remaining)| remaining > 0)
            .collect::<Vec<_>>();
        if needs.is_empty() {
            return Some(true);
        }
        // 最多 3 间房 × 4 席 × 2 种产品，联合候选池能放进一个 u32。
        let keep = needs.len() * self.seats;
        let mut member_bits = BTreeMap::new();
        let pools = [0, 1].map(|kind| {
            let mut values = timed
                .rates
                .iter()
                .enumerate()
                .map(|(i, row)| (i, row[kind]))
                .collect::<Vec<_>>();
            values.sort_unstable_by_key(|&(id, rate)| (std::cmp::Reverse(rate), id));
            values
                .into_iter()
                .take(keep)
                .map(|(id, rate)| {
                    let next = 1_u32 << member_bits.len();
                    (*member_bits.entry(id).or_insert(next), rate)
                })
                .collect::<Vec<_>>()
        });
        fn crews(
            pool: &[(u32, i64)],
            left: usize,
            outstanding: i64,
            members: u32,
            out: &mut Vec<u32>,
        ) {
            if outstanding <= 0 {
                out.push(members);
                return;
            }
            if left == 0 {
                return;
            }
            for (i, &(id, rate)) in pool.iter().enumerate() {
                if rate <= 0 {
                    break;
                }
                crews(
                    &pool[i + 1..],
                    left - 1,
                    outstanding - rate,
                    members | id,
                    out,
                );
            }
        }
        let mut choices = Vec::with_capacity(needs.len());
        for (kind, needed) in needs {
            let mut valid = Vec::new();
            crews(&pools[kind], self.seats, needed, 0, &mut valid);
            if valid.is_empty() {
                return Some(false);
            }
            choices.push(valid);
        }
        choices.sort_unstable_by_key(Vec::len);
        fn can_pack(choices: &[Vec<u32>], occupied: u32) -> bool {
            choices.split_first().is_none_or(|(first, tail)| {
                first
                    .iter()
                    .any(|&mask| mask & occupied == 0 && can_pack(tail, occupied | mask))
            })
        }
        Some(can_pack(&choices, 0))
    }

    /// 首段可保留历史速率或重新排班，末段还能沿用首段班组换配方。
    /// 两次排班相互独立，同一时段内不能跨房间复用干员。
    pub fn paired_work(
        &self,
        first_gold: usize,
        final_gold: usize,
        history: &[i64],
        seconds: [i64; 2],
    ) -> Option<i128> {
        let timed = self.timed.as_ref()?;
        let n = history.len();
        if !(1..=4).contains(&n)
            || first_gold >= 1 << n
            || final_gold >= 1 << n
            || seconds.iter().any(|&s| s <= 0)
            || history.iter().any(|&r| r < 0)
        {
            return None;
        }
        struct RoomWork {
            first_product: usize,
            last_product: usize,
            weights: [i128; 2],
            retained: [i128; 2],
        }
        let mut rooms = Vec::with_capacity(n);
        for (i, &old) in history.iter().enumerate() {
            let first = product_index(first_gold, i);
            let last = product_index(final_gold, i);
            let w0 = i128::from(self.weights[first]) * i128::from(seconds[0]);
            let w1 = i128::from(self.weights[last]) * i128::from(seconds[1]);
            rooms.push(RoomWork {
                first_product: first,
                last_product: last,
                weights: [w0, w1],
                retained: [w0.checked_mul(i128::from(old))?, w1.checked_mul(i128::from(old))?],
            });
        }
        let mut widest = 0_i128;
        for first_fresh in 0_usize..1 << n {
            for mut final_origin in 0..3_usize.pow(n as u32) {
                let mut cohorts = Vec::with_capacity(n);
                let mut final_seats = [0; 2];
                let mut stored = 0_i128;
                for (i, room) in rooms.iter().enumerate() {
                    let mut coefficients = [0; 3];
                    if first_fresh & (1 << i) == 0 {
                        stored = stored.checked_add(room.retained[0])?;
                    } else {
                        coefficients[room.first_product] = room.weights[0];
                    }
                    match final_origin % 3 {
                        0 => stored = stored.checked_add(room.retained[1])?,
                        1 => coefficients[2] = room.weights[1],
                        _ => final_seats[room.last_product] += self.seats,
                    }
                    final_origin /= 3;
                    if coefficients != [0; 3] {
                        cohorts.push(coefficients);
                    }
                }
                let first = timed.unique_team_pay(self.seats, cohorts)?;
                let second = i128::from(*self.rates.get(final_seats[0])?.get(final_seats[1])?)
                    .checked_mul(i128::from(seconds[1]))?;
                widest = widest.max(stored.checked_add(first)?.checked_add(second)?);
            }
        }
        Some(widest)
    }

    pub fn at(&self, gold_mask: usize, history: &[i64]) -> Option<i64> {
        let count = history.len();
        if !(1..=4).contains(&count) || gold_mask >= 1 << count || history.iter().any(|&v| v < 0) {
            return None;
        }
        let mut best = 0;
        for old_mask in 0..(1_usize << count) {
            let mut old = 0_i64;
            let mut fresh = [0; 2];
            for (i, &rate) in history.iter().enumerate() {
                let kind = product_index(gold_mask, i);
                if old_mask & (1 << i) != 0 {
                    old = old.checked_add(self.weights[kind].checked_mul(rate)?)?;
                } else {
                    fresh[kind] += self.seats;
                }
            }
            best = best.max(old.checked_add(*self.rates.get(fresh[0])?.get(fresh[1])?)?);
        }
        Some(best)
    }
}

pub(super) fn build(
    gold: &BTreeMap<i64, i64>,
    exp: &BTreeMap<i64, i64>,
    base: [i64; 2],
    rooms: usize,
    seats: usize,
    weights: [i64; 2],
) -> Option<MixedManufactureRate> {
    if !(1..=4).contains(&rooms)
        || !(1..=4).contains(&seats)
        || gold.is_empty()
        || gold.len() != exp.len()
        || base.iter().any(|&r| r < 0)
        || weights.iter().any(|&w| w <= 0)
    {
        return None;
    }
    let cap = rooms * seats;
    let mut dp = vec![vec![-1_i64; cap + 1]; cap + 1];
    dp[0][0] = 0;
    for (&id, &g) in gold {
        let &e = exp.get(&id)?;
        if g < 0 || e < 0 {
            return None;
        }
        let pay = [g.checked_mul(weights[0])?, e.checked_mul(weights[1])?];
        for i in (0..cap).rev() {
            for j in (0..cap - i).rev() {
                let score = dp[i][j];
                if score < 0 {
                    continue;
                }
                dp[i + 1][j] = dp[i + 1][j].max(score.checked_add(pay[0])?);
                dp[i][j + 1] = dp[i][j + 1].max(score.checked_add(pay[1])?);
            }
        }
    }
    // 允许空席，先按人数上限取最优值，再叠加房间基础产能。
    for i in 0..=cap {
        for j in 0..=cap - i {
            if i > 0 {
                dp[i][j] = dp[i][j].max(dp[i - 1][j]);
            }
            if j > 0 {
                dp[i][j] = dp[i][j].max(dp[i][j - 1]);
            }
        }
    }
    let gold_base = base[0].checked_mul(weights[0])?;
    let exp_base = base[1].checked_mul(weights[1])?;
    for i in (0..=cap).step_by(seats) {
        let g = gold_base.checked_mul((i / seats) as i64)?;
        for j in (0..=cap - i).step_by(seats) {
            let e = exp_base.checked_mul((j / seats) as i64)?;
            dp[i][j] = dp[i][j].checked_add(g)?.checked_add(e)?;
        }
    }
    Some(MixedManufactureRate {
        weights,
        seats,
        rates: dp,
        timed: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_use_of_a_first_roster_has_joint_per_worker_coefficients() {
        let g = [(1, 9), (2, 4), (3, 0)].into();
        let e = [(1, 6), (2, 0), (3, 3)].into();
        let any = [(1, 12), (2, 4), (3, 8)].into();
        let timed = timed_profiles(&g, &e, &any, [0, 0, 0]).unwrap();
        let weights = [[2, 0, 3], [0, 1, 2], [0, 0, 1]];
        for seats in [1, 2] {
            let mut expected = 0;
            for a in 0..4_usize {
                for b in 0..4_usize {
                    for c in 0..4_usize {
                        let choices = [a, b, c];
                        if (0..3).any(|g| choices.iter().filter(|&&p| p == g).count() > seats) {
                            continue;
                        }
                        let score = timed
                            .rates
                            .iter()
                            .zip(choices)
                            .map(|(r, group)| {
                                if group == 3 {
                                    0
                                } else {
                                    (0..3)
                                        .map(|i| i128::from(r[i]) * weights[group][i])
                                        .sum::<i128>()
                                }
                            })
                            .sum::<i128>();
                        expected = expected.max(score);
                    }
                }
            }
            assert_eq!(
                timed.unique_team_pay(seats, weights.to_vec()),
                Some(expected)
            );
        }
    }

    #[test]
    fn paired_work_considers_both_old_clock_and_a_reciped_initial_crew() {
        let g = [(1, 9)].into();
        let e = [(1, 7)].into();
        let any = [(1, 11)].into();
        let mut r = build(&g, &e, [1, 1], 1, 1, [2, 3]).unwrap();
        r.set_timed_profiles(timed_profiles(&g, &e, &any, [1, 1, 1]));
        assert_eq!(r.paired_work(1, 0, &[0], [10, 20]), Some(920));
        assert_eq!(r.paired_work(1, 0, &[50], [10, 20]), Some(4000));
        assert_eq!(r.paired_work(1, 0, &[0], [10, 0]), None);
    }

    #[test]
    fn a_worker_cannot_be_fresh_in_both_products() {
        let g = [(1, 9), (2, 4), (3, 0)].into();
        let e = [(1, 9), (2, 0), (3, 3)].into();
        let support = build(&g, &e, [1, 1], 2, 1, [1, 1]).unwrap();
        assert_eq!(support.at(1, &[0, 0]), Some(15)); // 4+9+2, not 9+9+2
        assert_eq!(support.at(1, &[17, 0]), Some(27)); // old Gold plus best fresh EXP
        assert_eq!(support.at(1, &[17, 18]), Some(35)); // permitting two stored rates
        assert_eq!(support.at(4, &[0, 0]), None);
        assert!(build(&g, &[(4, 9), (2, 0), (3, 3)].into(), [1, 1], 2, 1, [1, 1]).is_none());
    }

    #[test]
    fn matching_honors_both_recipe_weights_and_empty_seats() {
        let g = [(1, 9)].into();
        let e = [(1, 8)].into();
        assert_eq!(
            build(&g, &e, [1, 2], 2, 1, [1, 2]).unwrap().at(1, &[0, 0]),
            Some(21)
        );
        assert_eq!(
            build(&g, &e, [1, 2], 2, 1, [2, 1]).unwrap().at(1, &[0, 0]),
            Some(22)
        );
    }
    #[test]
    fn two_rooms_cannot_both_claim_a_single_necessary_early_worker() {
        let g = [(1, 20), (2, 6), (3, 4), (4, 2)].into();
        let e = [(1, 20), (2, 3), (3, 8), (4, 2)].into();
        let any = [(1, 20), (2, 6), (3, 8), (4, 2)].into();
        let mut support = build(&g, &e, [0, 0], 2, 1, [1, 1]).unwrap();
        support.set_timed_profiles(timed_profiles(&g, &e, &any, [0, 0, 0]));
        assert_eq!(
            support.opening_floors_possible(1, &[0, 0], &[10, 10]),
            Some(false)
        );
        assert_eq!(
            support.opening_floors_possible(1, &[10, 0], &[10, 10]),
            Some(true)
        );
        assert_eq!(
            support.opening_floors_possible(1, &[0, 0], &[6, 8]),
            Some(true)
        );
        assert_eq!(support.opening_floors_possible(1, &[0, 0], &[0]), None);
    }
}
