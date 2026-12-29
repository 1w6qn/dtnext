use super::ceiling::highest_experience_for_primary;
use super::premiums::{exact_paid_gold, remaining_gold_stock_upper, terminal_old_surplus_upper};
use super::*;

impl Envelope {
    pub(in super::super) fn required_final_premium_stations(
        &self, model: &Model<'_>, opening: &super::super::gold_requirement::OpeningPremium,
        node: &mut Node, shift: Shift, pool: &[i64],
    ) -> Option<FinalPremium> {
        let long = self.long_orders.as_ref()?;
        if !Self::enumerates_terminal_traders(model, node, shift) { return None; }
        let floor = self.terminal_cash_requires_new_premiums(model, node, shift, model.options.min_lmd, None);
        let need = opening.final_new_required.into_iter()
            .chain(floor.as_ref().map(|f| f.with_legacy)).max().filter(|&n| n > 0)?;
        let state = &mut node.state;
        let ban = opening.repeat_ban(state).map(|(_, id)| id);
        self.final_premium_stations_for_count(model, state, shift, pool, long, need, ban.as_deref(), floor.and_then(|f| f.outside_legacy_room))
    }

    pub(in super::super) fn final_premiums_from_real_cash_and_gold(
        &self, model: &Model<'_>, node: &mut Node, shift: Shift, pool: &[i64],
        terminal_bars: i64, root_bars: Option<i64>, already_required: i64,
    ) -> Option<FinalPremium> {
        if model.options.min_lmd <= 0 || !Self::enumerates_terminal_traders(model, node, shift) {
            return None;
        }
        let long = self.long_orders.as_ref()?;
        // 只按回执扣除实际消耗的赤金。缺少明细时退回末班独立产量上限。
        let gold = remaining_gold_stock_upper(root_bars, exact_paid_gold(node), terminal_bars);
        let floor = self.terminal_cash_requires_new_premiums(model, node, shift, model.options.min_lmd, Some(gold))?;
        if floor.with_legacy <= 0 || (floor.with_legacy <= already_required
            && floor.outside_legacy_room.as_ref().is_none_or(|(_, outside)| *outside <= already_required))
        { return None; }
        self.final_premium_stations_for_count(model, &mut node.state, shift, pool, long,
            floor.with_legacy.max(already_required), None, floor.outside_legacy_room)
    }

    /// 无硬性现金下限时也须保留主目标打平的方案。
    pub(in super::super) fn final_premium_stations_for_score(
        &self, model: &Model<'_>, node: &mut Node, shift: Shift, pool: &[i64],
        ceiling: &Ceiling, incumbent: candidates::Rank,
    ) -> Option<FinalPremium> {
        if !Self::enumerates_terminal_traders(model, node, shift) { return None; }
        let long = self.long_orders.as_ref()?;
        let experience_upper = ceiling.cash_bands.as_deref().and_then(|bands| {
            highest_experience_for_primary(bands, self.weights, incumbent.0, self.experience_quantum(model))
        }).map_or(ceiling.top.exp, |xp| xp.min(ceiling.top.exp));
        let wants = cash_floor_for_primary_tie(incumbent.0, experience_upper, self.weights)?;
        if wants <= model.options.min_lmd { return None; }
        let floor = self.terminal_cash_requires_new_premiums(model, node, shift, wants, Some(ceiling.qualified_gold_upper))?;
        if floor.with_legacy <= 0 { return None; }
        self.final_premium_stations_for_count(model, &mut node.state, shift, pool, long,
            floor.with_legacy, None, floor.outside_legacy_room)
    }

    fn final_premium_stations_for_count(
        &self, model: &Model<'_>, state: &mut PlayerState, shift: Shift, pool: &[i64],
        long: &rules::trading::LongOrderBound, need: i64, excluded_station: Option<&str>,
        outside_legacy: Option<(String, i64)>,
    ) -> Option<FinalPremium> {
        let duration = shift.end.checked_sub(shift.start)?;
        let site_need = |slot: &str| outside_legacy.as_ref().filter(|(owner, _)| owner != slot)
            .map_or(need, |(_, outside)| need.max(*outside));
        let legacy_cap = outside_legacy.as_ref().and_then(|_| long.surviving_legacy_premium_room(state, shift.start, shift.end));
        let mut stations: BTreeSet<_> = model.rooms.iter().filter(|r| r.kind == "TRADING").filter(|r| {
            let want = site_need(&r.id);
            Some(r.id.as_str()) != excluded_station
                && long.full_orders.last().is_none_or(|&global| want <= global)
                && legacy_cap.is_none_or(|(slot, cap)| slot != r.id || cap >= want)
                && long.new_in_station(state, &r.id, shift.start, duration).is_none_or(|cap| cap >= want)
        }).map(|r| r.id.clone()).collect();
        if need > 0 && !stations.is_empty() {
            if let Some(clock) = long.crew_order_clock(state, shift.start, duration) {
                // Use each station's actual inherited terminal opening.
                // Unknown clocks/rate profiles must leave that site open.
                // The relaxed roles may still use the same member twice;
                // never equate two normal eligible roster identities.
                stations.retain(|slot| {
                    let want = site_need(slot);
                    long.possible_station_new_premiums(&clock, state, slot, want,
                        |id| pool.binary_search(&id).is_ok()).is_none_or(|cap| cap >= want)
                });
            }
        }
        Some((long.holder, need, stations))
    }

    /// 即使全局无须拿满溢价，扣除已赚现金及其他来源后，末班持有者仍可能需要赚取新溢价。
    fn terminal_cash_requires_new_premiums(
        &self, model: &Model<'_>, node: &Node, shift: Shift, target: i64, maximum_gold: Option<i64>,
    ) -> Option<TerminalPremiumFloor> {
        let long = self.long_orders.as_ref()?;
        let bonus = i128::from(self.long_bonus?).max(0);
        let unit = i128::from(model.trading.gold_rate);
        if bonus == 0 || unit <= 0 || target <= 0 { return None; }
        let mut state = node.state.fork();
        if long.full_orders.len() != 2 || rules::accrue::building_clock(&mut state) != Some(shift.start) {
            return None;
        }
        let actual = state.object_keys(&["building", "rooms", "TRADING"])?;
        let model_rooms = model.rooms.iter().filter(|room| room.kind == "TRADING").collect::<Vec<_>>();
        if model_rooms.iter().any(|room| !room.auto_assignment)
            || actual.iter().map(String::as_str).collect::<BTreeSet<_>>()
                != model_rooms.iter().map(|room| room.id.as_str()).collect::<BTreeSet<_>>()
        {
            return None;
        }
        let full = *long.full_orders.last()?;
        // With anchoring disabled the common order envelope grants the
        // full last-visit limit plus all imported/pending and prior-holder
        // opening allowances, without assuming where the holder will go.
        let (all, visible) = self.remaining_premiums(model, &mut state, &[shift], false)?;
        let old = all.checked_sub(full)?;
        if old < 0 { return None; }
        let mut gold = i128::from(node.bars);
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            let recipe = current_formula(&mut state, &room.id)?;
            let formula = model.formulas.get(&recipe)?;
            if formula.item_id == GOLD_BAR {
                let ready = state.get_i64(&["building","rooms","MANUFACTURE",&room.id,"outputSolutionCnt"])
                    .unwrap_or(0).max(0);
                gold = gold.checked_add(i128::from(ready) * i128::from(formula.count.max(0)))?;
            }
        }
        for factory in &self.factories {
            gold = gold.checked_add(i128::from(factory.limit(&mut state, 1, model.input_capacity).0))?;
        }
        let keep = model.reserve.max(model.options.end_gold_reserve.unwrap_or(0));
        let gold = maximum_gold.map_or(gold, |bound| gold.min(i128::from(bound)));
        let regular = (gold - i128::from(keep)).max(0).checked_mul(unit)?
            .checked_add(i128::from(self.premium.max(0)))?
            .checked_add(i128::from(node.lmd))?;
        let base = regular.checked_add(terminal_old_surplus_upper(old, visible, bonus, self.imported_premium)?)?;
        let with_legacy = terminal_new_premium_cash_floor(target, base, bonus)?;
        let outside_legacy_room = (|| {
            if model.options.uses_drones_or_orundum()
                || old <= visible.map_or(0, |(count, _)| count)
            { return None; }
            let (site, _) = long.surviving_legacy_premium_room(&mut state, shift.start, shift.end)?;
            // This source can still be earned, but only by assigning the
            // holder here. Remove its single unknown credit elsewhere.
            let outside_base = regular.checked_add(terminal_old_surplus_upper(
                old.checked_sub(1)?, visible, bonus, self.imported_premium)?)?;
            let outside = terminal_new_premium_cash_floor(target, outside_base, bonus)?;
            (outside > with_legacy).then(|| (site.to_owned(), outside))
        })();
        Some(TerminalPremiumFloor { with_legacy, outside_legacy_room })
    }

    /// 旧单按实计价，未知时钟和新单给足溢价额度，不依赖持有者站位。
    fn terminal_payout_bonus_upper(&self, model: &Model<'_>, state: &mut PlayerState, shift: Shift) -> Option<i128> {
        let long = self.long_orders.as_ref()?;
        let bonus = i128::from(self.long_bonus?);
        let unit = model.trading.gold_rate;
        if bonus <= 0 || unit <= 0 || long.full_orders.len() != 2
            || model.options.uses_drones_or_orundum() || !shift.visit_at_end
            || !rules::trading::fixed_orders_enabled(state)
            || rules::accrue::building_clock(state) != Some(shift.start) { return None; }
        let actual = state.object_keys(&["building","rooms","TRADING"])?;
        let modeled = model.rooms.iter().filter(|r| r.kind == "TRADING").map(|r| r.id.as_str()).collect::<BTreeSet<_>>();
        if actual.iter().map(String::as_str).collect::<BTreeSet<_>>() != modeled
            || actual.iter().any(|slot| state.get_str(&["building","rooms","TRADING",slot,"strategy"]).as_deref() != Some("O_GOLD"))
        { return None; }
        let full = *long.full_orders.last()?;
        let (all, visible) = self.remaining_premiums(model, state, &[shift], false)?;
        let old = all.checked_sub(full)?;
        if old < 0 || full < 0 || visible.is_none() { return None; }
        i128::from(full).checked_mul(bonus)?
            .checked_add(terminal_old_surplus_upper(old, visible, bonus, self.imported_premium)?)?
            .checked_add(i128::from(self.premium.max(0)))
    }

    pub(in super::super) fn tighten_terminal_cash_after_receipts(
        &self, model: &Model<'_>, node: &Node, shift: Shift, root: &Ceiling, terminal: &mut Ceiling,
    ) -> Option<i64> {
        // This is the genuine second frame of the same two-visit hard
        // problem. Never use a projected candidate's receipts or a
        // tighter rank-conditional root stock as an inventory supply.
        if node.steps.iter().take(2).count() != 1 { return None; }
        let Some(paid) = exact_paid_gold(node) else { return None; };
        let Some(left) = root.qualified_gold_upper.checked_sub(paid).filter(|&v| v >= 0) else { return None; };
        let spendable = left.min(terminal.qualified_gold_upper)
            .saturating_sub(model.reserve.max(model.options.end_gold_reserve.unwrap_or(0))).max(0);
        let Some(extra) = self.terminal_payout_bonus_upper(model, &mut node.state.fork(), shift) else { return None; };
        let projected = i128::from(spendable).checked_mul(i128::from(model.trading.gold_rate))
            .and_then(|base| base.checked_add(extra))
            .and_then(|total| total.checked_add(i128::from(node.lmd)))
            .and_then(|cap| i64::try_from(cap).ok());
        let Some(cap) = projected.filter(|&v| v < terminal.top.lmd) else { return None; };
        let decrease = terminal.top.lmd.saturating_sub(cap);
        terminal.top.lmd = cap;
        terminal.rank = terminal.rank.min(model.rank(&terminal.top, true));
        if let Some(bands) = terminal.cash_bands.as_mut() {
            for band in bands { band.lmd_upper = band.lmd_upper.min(cap); }
        }
        Some(decrease)
    }
}
