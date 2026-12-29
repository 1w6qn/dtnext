use super::opening::Opening;
use super::{
    boxed_visit_mint_cap, eligibility_for_mints, fit_future_orders_with_history, fit_long_orders,
    future_whole_order_upper, history_stock_after_visit, joint_trade_rate, max_mints_with_premiums,
    possible_warmup_headstart, stock_rate_prefix, PlayerState, VisitPlan, WARMUP_ALPHA_SECONDS,
    WARMUP_BETA_SECONDS,
};
use crate::room::speed::TradeRates;

pub(super) struct VisitBounds {
    pub(super) rates: Vec<i64>,
    pub(super) full_orders: Vec<i64>,
    pub(super) max_orders: i64,
    pub(super) releases: Option<Vec<i64>>,
    pub(super) first_histories: Option<Vec<i64>>,
    pub(super) first_joint_rate: Option<i128>,
    pub(super) first_joint_mint_caps: Option<[usize; 2]>,
    pub(super) last_mint_test: Option<(i64, usize)>,
}

struct FirstVisit<'a> {
    opening: &'a Opening,
    speed: &'a TradeRates,
    shortest: i64,
    long: i64,
    opening_times: Vec<i64>,
    warmup_at: Option<(i64, i64)>,
    boxes: Option<Vec<(i64, i64, usize)>>,
}

// 允许所有暖机档沿用最长的历史暖机时间，覆盖换班同秒锁单。
fn warmup_times(state: &mut PlayerState, start: i64) -> Option<(i64, i64)> {
    let warmup = state
        .object_keys(&["building", "chars"])?
        .iter()
        .map(|key| possible_warmup_headstart(state, key, start))
        .max()
        .unwrap_or(0);
    Some((
        WARMUP_ALPHA_SECONDS.saturating_sub(warmup).max(0),
        WARMUP_BETA_SECONDS.saturating_sub(warmup).max(0),
    ))
}

impl VisitPlan<'_> {
    pub(super) fn project(
        &self,
        state: &mut PlayerState,
        opening: &Opening,
        speed: &TradeRates,
        shortest: i64,
        long: i64,
    ) -> Option<VisitBounds> {
        let curve = &speed.curve;
        let opening_times = opening.opening_times(curve)?;
        let warmup_at = warmup_times(state, self.start);
        let releases = opening.releases(curve, shortest, self.durations[0], warmup_at);
        let first_histories = opening.histories(self, speed);
        let first_joint_rate = first_histories
            .as_deref()
            .and_then(|history| joint_trade_rate(speed, history));
        let boxes = opening.boxes(self.limit, first_histories.as_deref(), shortest);
        let first = FirstVisit {
            opening,
            speed,
            shortest,
            long,
            opening_times,
            warmup_at,
            boxes,
        };

        let stock = (opening.initial + 1).min(self.limit) as usize;
        let left = first.delay(stock);
        let mut visits = VisitBounds {
            rates: Vec::new(),
            full_orders: Vec::new(),
            max_orders: opening.imported_clocks + i64::from(opening.staffed),
            releases,
            first_histories,
            first_joint_rate,
            first_joint_mint_caps: None,
            last_mint_test: None,
        };
        let profiles = self.anchored().then(|| stock_rate_prefix(curve)).flatten();
        let mut historical_stock = usize::try_from(opening.initial)
            .ok()
            .filter(|&n| profiles.as_ref().is_some_and(|p| n < p.len()));
        for (i, &duration) in self.durations.iter().enumerate() {
            if duration <= 0 {
                return None;
            }
            let trace = historical_stock.zip(profiles.as_deref());
            historical_stock = trace.and_then(|(prior, prefix)| {
                history_stock_after_visit(prefix, prior, duration, shortest)
            });
            let full = if i > 0 {
                // 无法确定库存历史时，允许从空队列起按全局峰值生产。
                let (rate, broad) = future_whole_order_upper(curve, duration, long)?;
                let full = trace
                    .and_then(|(prior, prefix)| {
                        fit_future_orders_with_history(prefix, prior, duration, shortest, long)
                    })
                    .map_or(broad, |fit| fit.min(broad));
                visits.rates.push(rate);
                full
            } else {
                first.full_orders(duration, stock, left, &mut visits)?
            };
            visits.full_orders.push(full);
            // 换班前可留一笔未完成锁单。最后一次收货后的锁单不产生收益。
            visits.max_orders = visits
                .max_orders
                .checked_add(full)?
                .checked_add(i64::from(i + 1 < self.durations.len()))?;
        }
        Some(visits)
    }
}

impl FirstVisit<'_> {
    fn delay(&self, stock: usize) -> i64 {
        if stock + 1 == self.speed.curve.len() {
            i64::MAX
        } else {
            self.shortest / self.speed.curve[stock].0
        }
    }

    // 免费首单后每次只做最短单，可逐笔换成当前库存下最快的班组。
    fn work(&self, duration: i64, mut stock: usize, mut left: i64) -> Option<i64> {
        let curve = &self.speed.curve;
        let mut remaining = duration;
        let mut work = 0_i64;
        while remaining > 0 {
            let seconds = remaining.min(left);
            work = work.checked_add(curve[stock].1.checked_mul(seconds)?)?;
            remaining -= seconds;
            left -= seconds;
            if left == 0 && stock + 1 < curve.len() {
                stock += 1;
                left = self.delay(stock);
            }
        }
        Some(work)
    }

    fn full_orders(
        &self,
        duration: i64,
        opening_max: usize,
        left: i64,
        visits: &mut VisitBounds,
    ) -> Option<i64> {
        let work = self.work(duration, opening_max, left)?;
        visits.rates.push((work - 1) / duration + 1);
        let continuous = work / self.long;
        let mut full = continuous.min(
            fit_long_orders(
                &self.speed.curve,
                opening_max,
                Some(&self.opening_times),
                duration,
                self.shortest,
                self.long,
                visits.releases.as_deref(),
            )
            .unwrap_or(continuous),
        );
        let (Some(rate), Some(original), Some((alpha, beta))) =
            (visits.first_joint_rate, &visits.releases, self.warmup_at)
        else {
            return Some(full);
        };
        while full > 0 {
            let Some(mut mints) = max_mints_with_premiums(
                duration,
                rate,
                self.opening.room_count(),
                self.shortest,
                self.long,
                full,
                original.len() - 1,
            ) else {
                break;
            };
            if let Some(boxed) = self.boxes.as_ref().and_then(|boxes| {
                boxed_visit_mint_cap(
                    self.speed,
                    boxes,
                    duration,
                    self.shortest,
                    self.long,
                    full,
                    mints,
                )
            }) {
                mints = boxed;
            }
            visits.last_mint_test = Some((full, mints));
            if visits.first_joint_mint_caps.is_none() {
                visits.first_joint_mint_caps = Some([original.len() - 1, mints]);
            }
            if mints == original.len() - 1 {
                break;
            }
            let Some(eligibility) = eligibility_for_mints(
                self.opening.uid,
                *self.opening.ids.last()?,
                mints,
                [alpha; 2],
                beta,
                None,
            ) else {
                break;
            };
            let Some(fitted) = fit_long_orders(
                &self.speed.curve,
                opening_max,
                Some(&self.opening_times),
                duration,
                self.shortest,
                self.long,
                Some(&eligibility),
            ) else {
                break;
            };
            if fitted >= full {
                break;
            }
            full -= 1;
        }
        Some(full)
    }
}
