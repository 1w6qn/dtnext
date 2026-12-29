//! 固定设施和练度时，按贸易站三席放宽排班、资源和跨站联动。

mod opening;
mod profile;

use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
struct Trader<'a> {
    speed: f64,
    limit: i64,
    penalty: i64,
    count: f64,
    diff: f64,
    tag: Option<(usize, f64)>,
    partner: Option<(usize, f64)>,
    matches: Vec<bool>,
    variable: Option<&'a ActiveBuff>,
}

impl Trader<'_> {
    fn bonus(&self, extra: i64, team: &[&Self], waive_penalty: bool) -> Option<f64> {
        let mut value = self.speed;
        if let Some((i, per)) = self.tag {
            value += per * team.iter().filter(|w| w.matches[i]).count() as f64;
        }
        if let Some((i, speed)) = self.partner {
            if team.iter().any(|w| w.matches[i]) {
                value += speed;
            }
        }
        if let Some(buff) = self.variable {
            // 锏的负上限与变动效率同时激活，其他人的负上限一律忽略。
            value +=
                trade_limit_speed_value(&buff.buff_id, &buff.description, extra + if waive_penalty { 0 } else { self.penalty })?.max(0.0);
        }
        Some(value)
    }
}

/// Single-member prices obtained from the actual package's relaxed crew
/// evaluations. Keeping an exclusion peak for every member of the winning
/// team is enough: any worker outside it has zero useful single-member
/// price. The update is single-pass and doesn't retain individual lineups.
#[derive(Default)]
struct CrewExclusion {
    peak: i64,
    winning: [usize; 3],
    without: [i64; 3],
}

impl CrewExclusion {
    fn observe(&mut self, lineup: [usize; 3], rate: i64) {
        if rate > self.peak {
            self.without = lineup.map(|i| self.winning.iter().position(|&old| old == i)
                .map_or(self.peak, |pos| self.without[pos]));
            self.winning = lineup;
            self.peak = rate;
        } else {
            for (j, &member) in self.winning.iter().enumerate() {
                if !lineup.contains(&member) { self.without[j] = self.without[j].max(rate); }
            }
        }
    }

    fn finish(&self) -> [i64; 8] {
        std::array::from_fn(|k| {
            if self.peak <= 0 { return i64::MAX; }
            // If every room paid the same nonnegative price for using a
            // given member, at most one room would actually owe that price.
            // Padding with three distinct zero workers includes empty teams.
            let others = self.without.iter().copied().min().unwrap_or(self.peak);
            self.peak.saturating_add((k as i64).saturating_mul(others))
        })
    }
}

pub(crate) struct TradeRates {
    pub curve: Vec<(i64, i64)>,
    pub base: i64,
    pub members: BTreeMap<i64, i64>,
    pub member_stock: BTreeMap<i64, [i64; 2]>,
    pub fresh_team_caps: [i64; 8],
}

/// Retain old and new complete control rosters independently. Later
/// assignments to other rooms may only remove occupants from the center.
pub fn conditioned_trade_opening_base(
    package: &Package, state: &mut PlayerState, slot: &str, chosen: &[i64], frozen: &[(String, Vec<i64>)],
) -> Option<i64> {
    if !multi_resource_speed_enabled(state) || !crate::trading::PRODUCTION_IDLE.enabled(state) { return None; }
    let slots = RoomSlot::registered(state);
    let old = previous_control_team(package, &slots, slot, chosen)?;
    let production = crate::resource_points::production_ceiling(package, state, &slots, frozen)?;
    let before = crate::mood::trade_control_ceiling(package, state, &production, Some(old), None)?;
    let after = crate::mood::trade_control_ceiling(package, state, &production, Some(chosen), None)?;
    let basic = basic_speed_buff(package, "TRADING")?.max(0.0);
    Some(((1.0 + 3.0 * basic + before.max(after)) * 10000.0 + 0.5).ceil() as i64 + 2)
}

/// Condition the control capacity on one necessary occupant. A smaller
/// final live center cannot retroactively reduce a rate written before it:
/// grant the complete original center independently.
pub fn trade_opening_base_with_required_center(
    package: &Package, state: &mut PlayerState, allowed: &[i64], mandatory: i64,
) -> Option<i64> {
    if mandatory <= 0 || !allowed.contains(&mandatory) || !multi_resource_speed_enabled(state)
        || !crate::trading::PRODUCTION_IDLE.enabled(state)
    { return None; }
    let slots = RoomSlot::registered(state);
    let original = &unique_control(&slots)?.members;
    let production = crate::resource_points::production_ceiling(package, state, &slots, &[])?;
    let old = crate::mood::trade_control_ceiling(package, state, &production, Some(original), None)?;
    let new = crate::mood::trade_control_ceiling(package, state, &production, Some(allowed), Some(mandatory))?;
    let basic = basic_speed_buff(package, "TRADING")?.max(0.0);
    Some(((1.0 + 3.0 * basic + old.max(new)) * 10_000.0 + 0.5).ceil() as i64 + 2)
}

#[derive(Default)]
struct Crew<'a> {
    seats: Vec<(bool, Trader<'a>)>,
    retain: bool,
    members: BTreeMap<i64, i64>,
    member_stock: BTreeMap<i64, [i64; 2]>,
}

impl Crew<'_> {
    fn rates(
        self,
        package: &Package,
        opening: &opening::Opening,
        control: f64,
        limit: i64,
    ) -> Option<TradeRates> {
        let mut best = vec![(0.0_f64, 0.0_f64); limit as usize + 1];
        let basic = basic_speed_buff(package, "TRADING")?;
        let fresh_base = 1.0 + 3.0 * basic.max(0.0) + control;
        let mut priced = CrewExclusion::default();
        for (i, (ha, a)) in self.seats.iter().enumerate() {
            for (j, (hb, b)) in self.seats.iter().enumerate().skip(i + 1) {
                for (k, (hc, c)) in self.seats.iter().enumerate().skip(j + 1) {
                    let team = [a, b, c];
                    let extra = a.limit + b.limit + c.limit;
                    let gain = a.bonus(extra, &team, false)?
                        + b.bonus(extra, &team, false)?
                        + c.bonus(extra, &team, false)?;
                    // 两种库存技能合用时，未超限的计数之和等于容量，超限时为两倍库存减容量。
                    let scale = team.iter().map(|w| w.count.max(w.diff)).sum::<f64>();
                    let capacity = (opening.base_limit + extra).min(limit);
                    // 匿名空位覆盖贡献者子集。仅对新班次计价，历史峰值另算。
                    let possible_gain = a.bonus(extra, &team, true)?
                        + b.bonus(extra, &team, true)?
                        + c.bonus(extra, &team, true)?;
                    let whole_stock_peak = possible_gain + scale.max(0.0) * (2 * limit) as f64;
                    let fresh =
                        ((fresh_base + whole_stock_peak).max(1.0) * 10000.0 + 0.5).ceil() as i64;
                    priced.observe([i, j, k], fresh.saturating_add(1));
                    for (stock, (any, long)) in best.iter_mut().enumerate() {
                        let value = gain + scale * capacity.max(2 * stock as i64 - 1) as f64;
                        *any = any.max(value);
                        if *ha || *hb || *hc || self.retain {
                            *long = long.max(value);
                        }
                        // 与库存无关的组合只更新零点，最后一次性合并。
                        if scale == 0.0 {
                            break;
                        }
                    }
                }
            }
        }
        let rate = |gain: f64| {
            let fresh = 3.0 * basic.max(0.0) + control + gain;
            ((1.0 + opening.saved_speed.max(fresh)) * 10000.0 + 0.5).ceil() as i64 + 1
        };
        let (a, b) = best[0];
        Some(TradeRates {
            curve: best
                .into_iter()
                .map(|(x, y)| (rate(a.max(x)), rate(b.max(y))))
                .collect(),
            base: ((1.0 + 3.0 * basic.max(0.0) + control) * 10000.0 + 0.5).ceil() as i64 + 2,
            members: self.members,
            member_stock: self.member_stock,
            fresh_team_caps: priced.finish(),
        })
    }
}

/// 含基础工时，按万分之一点/秒向上取整。按库存依次给出任意站及长单持有人所在站的上界。
pub(crate) fn long_order_rate_bound(
    package: &Package,
    state: &mut PlayerState,
    slots: &[RoomSlot],
    holder: i64,
    limit: i64,
) -> Option<TradeRates> {
    if !(1..=256).contains(&limit)
        || !multi_resource_speed_enabled(state)
        || !crate::trading::PRODUCTION_IDLE.enabled(state)
    {
        return None;
    }
    // 资源池同时校验内容包哈希和最高档技能选取所需的业务时钟。
    let production = crate::resource_points::production_ceiling(package, state, slots, &[])?;
    let control = crate::mood::trade_control_ceiling(package, state, &production, None, None)?;
    let opening = opening::Opening::read(package, state, slots, limit)?;
    let roster = opening::Roster::read(package, state, slots, &opening)?;
    let crew = roster.crew(package, &production, &opening, holder, limit)?;
    crew.rates(package, &opening, control, limit)
}
