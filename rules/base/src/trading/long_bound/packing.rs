use super::*;

pub(super) fn possible_warmup_headstart(state: &mut PlayerState, key: &str, start: i64) -> i64 {
    let saved = state.get_i64_or_zero(&["building", "chars", key, "warmupSec"]).max(0);
    let anchor = state.get_i64(&["building", "chars", key, "warmupTs"]).unwrap_or(start);
    saved.saturating_add(start.saturating_sub(anchor).max(0))
}

/// 交付前库存只增不减。每笔都允许换成该库存下最快的队伍，并向下取整工时。
pub(super) fn fit_long_orders(
    curve: &[(i64, i64)],
    opening_stock_max: usize,
    opening_times: Option<&[i64]>,
    seconds: i64,
    shortest: i64,
    long: i64,
    release_times: Option<&[i64]>,
) -> Option<i64> {
    fit_long_orders_with_tail(curve, opening_stock_max, opening_times, seconds, shortest, long, release_times, false)
}

/// A freshly minted carry need not be completed in this visit. Give
/// it zero work and allow locking even at the branch's highest stock.
pub(super) fn fit_long_orders_with_tail(
    curve: &[(i64, i64)], opening_stock_max: usize, opening_times: Option<&[i64]>,
    seconds: i64, shortest: i64, long: i64, release_times: Option<&[i64]>, carry: bool,
) -> Option<i64> {
    let width = curve.len();
    if width == 0 || width > 257 || opening_stock_max >= width {
        return None;
    }
    let mut earliest = vec![vec![i64::MAX; width]; width];
    for (stock, row) in earliest.iter_mut().enumerate().take(opening_stock_max + 1) {
        row[0] = opening_times.map_or(0, |times| times[stock]);
    }
    let mut best = 0;
    for (stock, &(any_rate, long_rate)) in curve.iter().enumerate().take(width - 1) {
        let short_seconds = shortest.checked_div(any_rate)?;
        let long_seconds = long.checked_div(long_rate)?;
        for added in 0..=stock {
            let start = earliest[stock][added];
            if start > seconds {
                continue;
            }
            let short_end = start.checked_add(short_seconds)?;
            earliest[stock + 1][added] = earliest[stock + 1][added].min(short_end);
            let release = release_times.map_or(0, |times| *times.get(added + 1).unwrap_or(&i64::MAX));
            let long_start = start.max(release);
            if long_start <= seconds {
                let long_end = long_start.checked_add(long_seconds)?;
                earliest[stock + 1][added + 1] = earliest[stock + 1][added + 1].min(long_end);
                let extra_ready = release_times.map_or(0, |times| *times.get(added + 2).unwrap_or(&i64::MAX));
                if long_end <= seconds && (!carry || extra_ready <= seconds) {
                    best = best.max(added + 1);
                }
            }
        }
    }
    Some(best as i64)
}

/// Maximize gross payout under relaxed work, but keep orders indivisible.
/// Starting/inherited orders are accounted outside this budget.
pub(super) fn packed_order_cash(work: i128, jobs: &[(i128, i128); 3]) -> Option<i128> {
    let [(unit, base), (middle, middle_pay), (large, large_pay)] = *jobs;
    if work < 0 || jobs.iter().any(|&(cost, pay)| cost <= 0 || pay < 0) {
        return None;
    }
    let mut linear = 0_i128;
    for &(cost, pay) in jobs {
        linear = linear.max(work.checked_mul(pay)?.checked_div(cost)?);
    }
    // Beyond the small station domain, retain the continuous envelope.
    // The product also caps work for caller-supplied very long shifts.
    if (work / middle).checked_add(1)?.checked_mul((work / large).checked_add(1)?)? > 4096 {
        return Some(linear);
    }
    let mut packed = 0_i128;
    for n in 0..=work / large {
        let after_large = work - n * large;
        for m in 0..=after_large / middle {
            let rem = after_large - m * middle;
            let cash = n.checked_mul(large_pay)?
                .checked_add(m.checked_mul(middle_pay)?)?
                .checked_add((rem / unit).checked_mul(base)?)?;
            packed = packed.max(cash);
        }
    }
    Some(packed.min(linear))
}

/// 交付可能清空库存而未覆盖旧速率，因此低库存也能沿用没有长单持有者的高效班组速率。
pub(super) fn future_whole_order_upper(curve: &[(i64, i64)], seconds: i64, long: i64) -> Option<(i64, i64)> {
    if seconds <= 0 || long <= 1 { return None; }
    let rate = curve.iter().map(|&(any, with_holder)| any.max(with_holder)).max()?.checked_add(1)?;
    if rate <= 0 { return None; }
    let work = i128::from(rate).checked_mul(i128::from(seconds))?;
    let slots = i128::try_from(curve.len().checked_sub(1)?).ok()?;
    let full = i64::try_from((work / i128::from(long - 1)).min(slots)).ok()?;
    Some((rate, full))
}

pub(super) fn stock_rate_prefix(curve: &[(i64, i64)]) -> Option<Vec<i64>> {
    let mut peak = 0_i64;
    let mut prefix = Vec::with_capacity(curve.len());
    for &(any, with_holder) in curve {
        if any <= 0 || with_holder <= 0 { return None; }
        peak = peak.max(any).max(with_holder);
        prefix.push(peak.checked_add(1)?);
    }
    (!prefix.is_empty()).then_some(prefix)
}

/// 交付能降低当前库存，却不会降低已达到的库存峰值。
pub(super) fn history_stock_after_visit(prefix: &[i64], prior: usize, seconds: i64, shortest: i64) -> Option<usize> {
    if seconds <= 0 || shortest <= 1 { return None; }
    let inherited = *prefix.get(prior)?;
    let limit = prefix.len().checked_sub(1)?;
    // Gift this period's incoming order even if it requires real work.
    let mut stock = prior.checked_add(1)?.min(limit);
    let mut left = seconds;
    while stock < limit {
        let needed = (shortest - 1).checked_div(inherited.max(*prefix.get(stock)?))?;
        if needed > left { break; }
        left = left.checked_sub(needed)?;
        stock += 1;
    }
    Some(stock)
}

/// 保留的速率只能来自此前班次可达到的库存。
pub(super) fn fit_future_orders_with_history(
    prefix: &[i64], prior: usize, seconds: i64, shortest: i64, long: i64,
) -> Option<i64> {
    let inherited = *prefix.get(prior)?;
    let limit = prefix.len().checked_sub(1)?;
    let opening = prior.checked_add(1)?.min(limit);
    let curve = prefix.iter().map(|&rate| {
        let any = rate.max(inherited);
        (any, any)
    }).collect::<Vec<_>>();
    fit_long_orders(&curve, opening, None, seconds, shortest.checked_sub(1)?, long.checked_sub(1)?, None)
}

/// 位序依次为未暖机、单 α、双 α 和单 β。上界允许被其他技能压制的组合。
pub(super) fn earliest_premium(mask: u8, alpha: [i64; 2], beta: i64) -> i64 {
    [0, alpha[0], alpha[1], beta].into_iter().enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0).map(|(_, when)| when)
        .min().unwrap_or(i64::MAX)
}
