use std::collections::BTreeMap;

/// Weighted simultaneous-work upper bound. Historic projections may
/// reuse workers independently; only truly fresh rooms compete for seats.
pub struct MixedManufactureRate {
    pub weights: [i64; 2],
    seats: usize,
    rates: Vec<Vec<i64>>,
}

impl MixedManufactureRate {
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
                let kind = usize::from(gold_mask & (1 << i) == 0);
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
    let cap = rooms.checked_mul(seats)?;
    let mut dp = vec![vec![-1_i64; cap + 1]; cap + 1];
    dp[0][0] = 0;
    for (&id, &g) in gold {
        let &e = exp.get(&id)?;
        if g < 0 || e < 0 {
            return None;
        }
        let pay = [g.checked_mul(weights[0])?, e.checked_mul(weights[1])?];
        for i in (0..=cap).rev() {
            for j in (0..=cap - i).rev() {
                let score = dp[i][j];
                if score < 0 || i + j == cap {
                    continue;
                }
                dp[i + 1][j] = dp[i + 1][j].max(score.checked_add(pay[0])?);
                dp[i][j + 1] = dp[i][j + 1].max(score.checked_add(pay[1])?);
            }
        }
    }
    // Unfilled seats are valid. Before adding the room baselines, take
    // the at-most closure of the table of distinct actual operators.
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
    for i in (0..=cap).step_by(seats) {
        for j in (0..=cap - i).step_by(seats) {
            let g = base[0]
                .checked_mul(weights[0])?
                .checked_mul((i / seats) as i64)?;
            let e = base[1]
                .checked_mul(weights[1])?
                .checked_mul((j / seats) as i64)?;
            dp[i][j] = dp[i][j].checked_add(g)?.checked_add(e)?;
        }
    }
    Some(MixedManufactureRate {
        weights,
        seats,
        rates: dp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
