//! 固定设施和练度时，按贸易站三席放宽排班、资源和跨站联动。
use super::*;
use std::collections::BTreeMap;
use crate::trading::{named_order_limit, static_order_limit};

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
    if !multi_resource_speed_enabled(state) || !crate::trading::production_idle_enabled(state) { return None; }
    let slots = room_slots_of(state);
    let mut centers = slots.iter().filter(|(_, kind, _, _)| kind == "CONTROL");
    let (id, _, level, old) = centers.next()?;
    if id != slot || centers.next().is_some() { return None; }
    let limit = usize::try_from(crate::room_capacity(package, "CONTROL", *level)?).ok()?;
    if chosen.len() > limit || old.len() > limit { return None; }
    let (pool, _) = crate::resource_points::production_pool_with_frozen_crew(package, state, frozen)?;
    let before = crate::mood::trade_control_ceiling(package, state, &pool, Some(old), None)?;
    let after = crate::mood::trade_control_ceiling(package, state, &pool, Some(chosen), None)?;
    let basic = basic_speed_buff(package, "TRADING").unwrap_or(ROOM_SPEEDS[1].3).max(0.0);
    Some(((1.0 + 3.0 * basic + before.max(after)) * 10000.0 + 0.5).ceil() as i64 + 2)
}

/// Condition the control capacity on one necessary occupant. A smaller
/// final live center cannot retroactively reduce a rate written before it:
/// grant the complete original center independently.
pub fn trade_opening_base_with_required_center(
    package: &Package, state: &mut PlayerState, allowed: &[i64], mandatory: i64,
) -> Option<i64> {
    if mandatory <= 0 || !allowed.contains(&mandatory) || !multi_resource_speed_enabled(state)
        || !crate::trading::production_idle_enabled(state)
    { return None; }
    let slots = room_slots_of(state);
    let mut centers = slots.iter().filter(|(_, kind, _, _)| kind == "CONTROL");
    let (_, _, _, original) = centers.next()?;
    if centers.next().is_some() { return None; }
    let pool = crate::resource_points::production_pool_ceiling(package, state)?;
    let old = crate::mood::trade_control_ceiling(package, state, &pool, Some(original), None)?;
    let new = crate::mood::trade_control_ceiling(package, state, &pool, Some(allowed), Some(mandatory))?;
    let basic = basic_speed_buff(package, "TRADING").unwrap_or(ROOM_SPEEDS[1].3).max(0.0);
    Some(((1.0 + 3.0 * basic + old.max(new)) * 10_000.0 + 0.5).ceil() as i64 + 2)
}

/// 含基础工时，按万分之一点/秒向上取整。按库存依次给出任意站及长单持有人所在站的上界。
pub(crate) fn long_order_rate_bound(
    package: &Package,
    state: &mut PlayerState,
    holder: i64,
    limit: i64,
) -> Option<TradeRates> {
    if !(1..=256).contains(&limit)
        || !multi_resource_speed_enabled(state)
        || !crate::trading::production_idle_enabled(state)
    {
        return None;
    }
    // 资源池同时校验内容包哈希和最高档技能选取所需的业务时钟。
    let pool = crate::resource_points::production_pool_ceiling(package, state)?;
    let control = crate::mood::trade_control_ceiling(package, state, &pool, None, None)?;
    let slots = room_slots_of(state);
    let fixed: HashSet<_> = slots
        .iter()
        .filter(|(_, room, _, _)| {
            !matches!(room.as_str(), "MANUFACTURE" | "TRADING" | "CONTROL" | "DORMITORY")
        })
        .flat_map(|(_, _, _, members)| members.iter().copied())
        .collect();
    let mut old = 0.0_f64;
    let mut level = 0;
    for (slot, _, lv, members) in slots.iter().filter(|s| s.1 == "TRADING") {
        if *lv > 3 || members.len() > 3 {
            return None;
        }
        level = level.max(*lv);
        let speed = state
            .get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"])
            .unwrap_or_default();
        let imported_limit = state.get_i64(&["building", "rooms", "TRADING", slot, "buff", "limit"]).unwrap_or(0);
        if speed <= -1.0 || imported_limit > limit {
            return None;
        }
        old = old.max(speed);
    }
    let base = crate::trading::load_trading_constants(package).order_limit(level);
    let mut roster = Vec::new();
    let mut central = Vec::new();
    let mut unknown = false;
    let mut lines = slots.iter().filter(|s| s.1 == "MANUFACTURE").count() as i64;
    for key in state.object_keys(&["troop", "chars"])? {
        let inst = key.parse::<i64>().ok()?;
        let id = state.get_str(&["troop", "chars", &key, "charId"])?;
        let lv = state
            .get_i64(&["troop", "chars", &key, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &key, "evolvePhase"])
            .unwrap_or(0);
        let skills =
            |room| active_buffs_with_slot_selection(package, &id, lv, phase, room, false, true);
        if fixed.contains(&inst) {
            roster.push((inst, id, Vec::new()));
            continue;
        }
        central.extend(
            skills("CONTROL").into_iter().filter(|b| {
                named_order_limit(b).is_some() || crate::mood::control_trade_limit(b) > 0
            }),
        );
        let buffs = skills("TRADING");
        unknown |= character_name(package, &id).is_none();
        lines += durin_provider_lines(&buffs, i64::MAX);
        roster.push((inst, id, buffs));
    }
    if slots
        .iter()
        .flat_map(|s| &s.3)
        .any(|id| !roster.iter().any(|r| r.0 == *id))
    {
        return None;
    }
    // 假定所有制造站生产赤金，提供者全部在岗且额外产线均可跨站使用。
    let gold = lines
        + roster
            .iter()
            .flat_map(|r| &r.2)
            .filter(|b| b.buff_id.starts_with("trade_ord_line_gold"))
            .map(|b| gold_line_provider_value(&b.description, lines))
            .sum::<i64>();
    let mut retain = false;
    let mut workers = Vec::new();
    let mut conditions = Vec::new();
    for (inst, id, buffs) in &roster {
        if fixed.contains(inst) {
            continue;
        }
        let mut worker = Trader::default();
        for b in &central {
            if let Some((name, value)) = named_order_limit(b) {
                if character_name(package, id) == Some(name) {
                    worker.limit += value.max(0);
                }
            } else if crate::mood::matches_described_faction(package, id, &b.description) {
                worker.limit += crate::mood::control_trade_limit(b);
            }
        }
        let mut groups = HashSet::new();
        for b in buffs {
            let group = buff_group_key(&b.buff_id);
            if !groups.insert(group) {
                return None;
            }
            let delta = static_order_limit(b, level).unwrap_or(0);
            worker.limit += delta.max(0);
            worker.penalty += delta.min(0);
            if !ROOM_SPEEDS[1].2.iter().any(|p| group.starts_with(p)) {
                continue;
            }
            let desc = b.description.as_str();
            let p = parse_percent_values(desc);
            let positive = || p.iter().copied().filter(|v| *v > 0.0).sum::<f64>();
            worker.speed += match group {
                "trade_ord_limit_count" => {
                    worker.count = order_state_speed_value(&b.buff_id, desc, 1, 1)?;
                    0.0
                }
                "trade_ord_limit_diff" => {
                    worker.diff = order_state_speed_value(&b.buff_id, desc, 0, 1)?;
                    0.0
                }
                "trade_ord_spd_variable3" => {
                    worker.variable = Some(b);
                    0.0
                }
                "trade_ord_spd_variable2" => {
                    if p.iter().any(|&v| v < 0.0) { return None; }
                    station_scaled_bonus(desc, f64::MAX)?
                }
                "trade_ord_line_durin" | "trade_ord_line_gold" | "trade_ord_spd&gold" => {
                    if p.iter().any(|&v| v < 0.0) { return None; }
                    gold_line_value(desc, gold)
                }
                "trade_ord_spd&dorm&lv" => p.first()?.max(0.0) * dorm_level_total(&slots) as f64,
                "trade_ord_spd&limit&bd" | "trade_ord_spd_bd_n2" => {
                    if p.iter().any(|&v| v < 0.0) { return None; }
                    resource_scaled_bonus_all(desc, &pool)?
                }
                "trade_ord_spd&share" => p.first()?.max(0.0) * 2.0,
                "trade_ord_spd&limit_tag" | "trade_ord_spd_par" if p.len() == 1 => {
                    if worker.tag.is_some() { return None; }
                    worker.tag = Some((conditions.len(), p[0].max(0.0)));
                    conditions.push((
                        term_member_names(package, &description_term_id(desc)?),
                        false,
                    ));
                    0.0
                }
                "trade_ord_spd&multiPar" => {
                    // 具名联动逐个解析同站姓名，失败时整站保留前一班投影。
                    let names = term_member_names(package, "cc.angel");
                    if b.buff_id != "trade_ord_spd&multiPar[100]"
                        || !names.iter().any(|s| s == "能天使")
                        || p.len() != 2
                    {
                        return None;
                    }
                    retain |= unknown;
                    if worker.partner.is_some() { return None; }
                    worker.partner = Some((conditions.len(), p[1].max(0.0)));
                    conditions.push((names, false));
                    p[0].max(0.0)
                }
                "trade_ord_spd&cost_P" => {
                    // 姓名无法解析时，条件投影可能退回直接百分比。
                    if worker.partner.is_some() { return None; }
                    worker.partner = Some((conditions.len(), positive()));
                    conditions.push((vec![keyword_after(desc, "当与")?.to_owned()], true));
                    0.0
                }
                "trade_ord_spd"
                | "trade_ord_spd&cost"
                | "trade_ord_spd&limit"
                | "trade_ord_spd&par"
                | "trade_ord_spd&wt"
                | "trade_ord_spd_ext"
                    if !count_based(desc) =>
                {
                    positive()
                }
                _ => return None,
            };
        }
        workers.push((*inst, id, worker));
    }
    let mut crew = Vec::new();
    let mut ceilings = BTreeMap::new();
    let mut stock_profiles = BTreeMap::new();
    for (inst, id, mut worker) in workers {
        let name = character_name(package, id);
        worker.matches = conditions
            .iter()
            .map(|(names, fallback)| name.map_or(*fallback, |n| names.iter().any(|s| s == n)))
            .collect();
        let stock_coeff = worker.count.max(worker.diff).max(0.0);
        let mut fixed = worker.speed.max(0.0)
            + worker.tag.map_or(0.0, |(_, v)| v.max(0.0) * 3.0)
            + worker.partner.map_or(0.0, |(_, v)| v.max(0.0));
        if let Some(variable) = worker.variable {
            fixed += trade_limit_speed_value(&variable.buff_id, &variable.description, limit)?.max(0.0);
        }
        let individual = fixed + stock_coeff * (2 * limit) as f64;
        ceilings.insert(inst, (individual * 10000.0 + 0.5).ceil() as i64);
        stock_profiles.insert(inst, [
            (fixed * 10000.0 + 0.5).ceil() as i64,
            (stock_coeff * 10000.0).ceil() as i64,
        ]);
        if inst == holder
            || worker.tag.is_some()
            || worker.partner.is_some()
            || worker.matches.contains(&true)
            || worker.limit > 0
            || worker.speed > 0.0
            || worker.variable.is_some()
            || worker.count > 0.0
            || worker.diff > 0.0
        {
            crew.push((inst == holder, worker));
        }
    }
    // 空位也按满员给基础加成。能沿用旧投影时，来源班次可没有长单持有人。
    crew.extend((0..3).map(|_| {
        (
            false,
            Trader {
                matches: vec![false; conditions.len()],
                ..Trader::default()
            },
        )
    }));
    let mut best = vec![(0.0_f64, 0.0_f64); limit as usize + 1];
    let basic = basic_speed_buff(package, "TRADING").unwrap_or(ROOM_SPEEDS[1].3);
    let fresh_base = 1.0 + 3.0 * basic.max(0.0) + control;
    let mut priced = CrewExclusion::default();
    for (i, (ha, a)) in crew.iter().enumerate() {
        for (j, (hb, b)) in crew.iter().enumerate().skip(i + 1) {
            for (k, (hc, c)) in crew.iter().enumerate().skip(j + 1) {
                let team = [a, b, c];
                let extra = a.limit + b.limit + c.limit;
                let gain =
                    a.bonus(extra, &team, false)? + b.bonus(extra, &team, false)? + c.bonus(extra, &team, false)?;
                // 两种库存技能合用时，未超限的计数之和等于容量，超限时为两倍库存减容量。
                let scale = team.iter().map(|w| w.count.max(w.diff)).sum::<f64>();
                let capacity = (base + extra).min(limit);
                // Each positive active subset also occurs as a team with
                // anonymous zero seats. Price only the members contributing
                // to that fresh projection; inherited peaks are separate.
                let possible_gain = a.bonus(extra, &team, true)? + b.bonus(extra, &team, true)? + c.bonus(extra, &team, true)?;
                let whole_stock_peak = possible_gain + scale.max(0.0) * (2 * limit) as f64;
                let fresh = ((fresh_base + whole_stock_peak).max(1.0) * 10000.0 + 0.5).ceil() as i64;
                priced.observe([i, j, k], fresh.saturating_add(1));
                for (stock, (any, long)) in best.iter_mut().enumerate() {
                    let value = gain + scale * capacity.max(2 * stock as i64 - 1) as f64;
                    *any = any.max(value);
                    if *ha || *hb || *hc || retain {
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
        ((1.0 + old.max(fresh)) * 10000.0 + 0.5).ceil() as i64 + 1
    };
    let (a, b) = best[0];
    Some(TradeRates {
        curve: best.into_iter().map(|(x, y)| (rate(a.max(x)), rate(b.max(y)))).collect(),
        base: ((1.0 + 3.0 * basic.max(0.0) + control) * 10000.0 + 0.5).ceil() as i64 + 2,
        members: ceilings,
        member_stock: stock_profiles,
        fresh_team_caps: priced.finish(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_worker_price_counts_one_peak_then_the_best_team_without_them() {
        let mut price = CrewExclusion::default();
        for (crew, rate) in [([0, 1, 2], 22_000), ([3, 4, 5], 13_000), ([0, 3, 4], 17_000), ([1, 2, 5], 11_000)] {
            price.observe(crew, rate);
        }
        assert_eq!(&price.finish()[..3], &[22_000, 35_000, 48_000]);
    }

    #[test]
    fn exclusion_rates_survive_winner_changes_and_cover_disjoint_crews() {
        let roster = (0..8).collect::<Vec<_>>();
        let mut options = Vec::new();
        for &(a, b) in &[(3, 17), (7, 6), (1, 41)] {
            options.clear();
            for (i, &x) in roster.iter().enumerate() {
                for (j, &y) in roster.iter().enumerate().skip(i + 1) {
                    for &z in roster.iter().skip(j + 1) {
                        let cx = (i64::try_from((x + a) * (y + b) + (z * a + x) % 5).unwrap() % 43) + 10_000;
                        options.push(([x, y, z], cx));
                    }
                }
            }
            let mut price = CrewExclusion::default();
            for &(team, rate) in &options { price.observe(team, rate); }
            for (i, id) in price.winning.iter().enumerate() {
                assert_eq!(price.without[i], options.iter().filter(|(crew, _)| !crew.contains(id)).map(|(_, rate)| *rate).max().unwrap());
            }
            for &(p, x) in &options {
                for &(q, y) in &options {
                    if p.iter().all(|u| !q.contains(u)) { assert!(x + y <= price.finish()[1]); }
                }
            }
        }
    }
}
