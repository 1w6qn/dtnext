use super::premiums::legacy_coupon_first_cases;
use super::*;

impl Envelope {
    pub(in super::super) fn gold_opening_requirement(
        &self, model: &Model<'_>, opening: &Node, shifts: &[Shift], pool: &[i64],
    ) -> Option<super::super::gold_requirement::GoldRequirement> {
        if model.options.min_lmd <= 0 || self.price <= 0 || model.staff_limit(opening) == 0
            || model.rooms.iter().filter(|r| r.kind == "CONTROL" && r.auto_assignment).count() != 1
            || model.rooms.iter().any(|r| r.kind == "MANUFACTURE" && (!r.auto_assignment || r.seats != 3))
        {
            return None;
        }
        let work = self.work.as_ref()?;
        let profile = work.speed.opening_gold_crews.as_ref()?;
        let long = self.long_orders.as_ref()?;
        let long_bonus = i128::from(self.long_bonus?);
        let premium = i128::from(self.imported_premium) + i128::from(self.premium) * (shifts.len() as i128)
            + i128::from(long.max_orders) * long_bonus;
        let shortfall = i128::from(model.options.min_lmd) - i128::from(opening.lmd) - premium;
        if shortfall <= 0 { return None; }
        // 旧单溢价与长单加成已另计。普通新单用内容包单价，避免重复计入兜底价中的加成。
        let price = i128::from(model.trading.gold_rate);
        if price <= 0 { return None; }
        let spend = (shortfall + price - 1) / price;
        let mut state = opening.state.fork();
        let mut ready = 0_i128;
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            let id = current_formula(&mut state, &room.id)?;
            let formula = model.formulas.get(&id)?;
            if formula.item_id == GOLD_BAR {
                let n = state.get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "outputSolutionCnt"])
                    .unwrap_or(0).max(0);
                ready = ready.checked_add(i128::from(n) * i128::from(formula.count.max(0)))?;
            }
        }
        let keep = model.reserve.max(model.options.end_gold_reserve.unwrap_or(0));
        let needed = i64::try_from(spend + i128::from(keep) - i128::from(opening.bars) - ready).ok()?;
        let (rate, total_new_gold, production) = work.gold_opening_min_rate(model, &mut state, shifts, needed)?;
        let mut required = if let Some(mut roles) = super::super::gold_requirement::necessary(profile, pool, rate) {
            roles.production = Some(production);
            roles
        } else {
            let all_gold = (1_usize << production.rooms.len()) - 1;
            let history = work.history_after_recipe_prefix(model, &mut state, shifts[0].start, all_gold)
                .and_then(|rates| <[i64; 3]>::try_from(rates).ok())
                .map(|rates| rates.map(|value| value.min(profile.prior_peak)))
                .unwrap_or([profile.prior_peak; 3]);
            super::super::gold_requirement::necessary_from_joint_batches(profile, pool, rate, production, history)?
        };
        let factory_prefix: [Vec<i64>; 3] = Default::default();
        if !required.factory_prefixes_can_pack(&factory_prefix) {
            required.production_impossible = true;
            return Some(required);
        }
        // 其余来源的溢价和赤金按最大值计入后，缺口只能由首班持有者补足。
        let first_full = long.full_orders.first().copied().unwrap_or(0);
        let all_trade_auto = model.rooms.iter().filter(|r| r.kind == "TRADING")
            .all(|r| r.auto_assignment);
        let max_spend = (i128::from(opening.bars) + ready + i128::from(total_new_gold) - i128::from(keep)).max(0);
        // 这里只报告总工时估计，不参与剪枝。
        let paid_trade_work = (|| -> std::result::Result<_, &'static str> {
            if !all_trade_auto || model.options.uses_drones_or_orundum()
                || shifts.iter().any(|s| !s.can_plan() || !s.visit_at_end)
            { return Err("unsupported-actions"); }
            let durations = shifts.iter().map(|s| s.end.checked_sub(s.start)).collect::<Option<Vec<_>>>()
                .ok_or("invalid-visit-duration")?;
            let mut old = Vec::new();
            let mut unlocked = 0;
            for room in model.rooms.iter().filter(|r| r.kind == "TRADING") {
                let id = room.id.as_str();
                let current = state.get(&["building", "rooms", "TRADING", id]).ok_or("missing-room")?;
                if current["strategy"].as_str() != Some("O_GOLD") { return Err("non-gold-trade"); }
                for order in current["stock"].as_array().ok_or("missing-stock")? {
                    let Some(parsed) = gold_order(id, order) else { continue; };
                    old.push([parsed.cost, parsed.lmd, 0]);
                }
                let pending = dtnext_rules_core::ext::ext_get(&mut state, &["building", "pendingTrade", id]);
                if let Some(order) = pending {
                    let parsed = gold_order(id, &order).ok_or("unsupported-locked-trade")?;
                    if current["next"]["order"].as_i64() != Some(parsed.id) { return Err("unmatched-locked-trade"); }
                    // 旧锁单免计工时，仍须扣除交付库存。
                    old.push([parsed.cost, parsed.lmd, 0]);
                } else {
                    unlocked += 1;
                }
            }
            let target = model.options.min_lmd.checked_sub(opening.lmd).ok_or("invalid-pay-target")?;
            let gold = i64::try_from(max_spend).map_err(|_| "invalid-gold-budget")?;
            let low = long.paid_trade_work_lower_bound(*model.trading, gold, target, &old, unlocked)
                .ok_or("unsupported-paid-state-space")?;
            let high = long.total_trade_work_upper_bound(&durations).and_then(|v| i64::try_from(v).ok())
                .ok_or("unproven-trade-work-capacity")?;
            Ok([low, high])
        })();
        match paid_trade_work {
            Ok([i64::MAX, _]) => required.paid_trade_work_unavailable = Some("relaxed-orders-insufficient"),
            Ok(pair) => required.paid_trade_work = Some(pair),
            Err(reason) => required.paid_trade_work_unavailable = Some(reason),
        }
        let remaining_cash = i128::from(model.options.min_lmd) - (
            i128::from(opening.lmd) + max_spend * price + premium - i128::from(first_full) * long_bonus);
        if long_bonus > 0 && first_full > 0 && remaining_cash > 0 && all_trade_auto {
            let covers = (remaining_cash + long_bonus - 1) / long_bonus;
            let first = &shifts[0];
            let duration = first.end.checked_sub(first.start)?;
            let mut manufacturers = required.indispensable_workers();
            if required.min_hunters == required.hunters.len() {
                manufacturers.extend(required.hunters.iter().copied());
            }
            let permits_trade = |id: &i64| *id != required.controller && !manufacturers.contains(id);
            let holder_can_trade = permits_trade(&long.holder);
            let possible_center = pool.iter().copied().filter(|id| *id != long.holder && !manufacturers.contains(id)).collect::<Vec<_>>();
            let center_base = model.rooms.iter().find(|r| r.kind == "CONTROL" && r.auto_assignment)
                .and_then(|_| rules::room::speed::trade_opening_base_with_required_center(
                    model.package, &mut state, &possible_center, required.controller));
            let synthetic = long.strongest_relaxed_holder_crew(pool.iter().copied().filter(|id| permits_trade(id)));
            let clock = long.crew_order_clock(&mut state, first.start, duration);
            let needed_premiums = i64::try_from(covers).ok()?;
            // 旧单留到末班会挤占新单溢价。若一笔溢价也不能少，持有者必须首班在该站赚取旧单溢价，交单可延后。
            let anchored_legacy = !model.options.uses_drones_or_orundum()
                && long.first_synchronized_ids.is_some()
                && long.legacy_premium_terminal_cap.is_some();
            let all_premiums_required = anchored_legacy && covers == i128::from(first_full)
                && i128::from(model.options.min_lmd)
                    > i128::from(opening.lmd) + max_spend * price + premium - long_bonus;
            let legacy_coupon_floor = anchored_legacy.then(|| {
                let other_credit = i128::from(self.imported_premium)
                    + i128::from(self.premium) * (shifts.len() as i128);
                let need = i128::from(model.options.min_lmd)
                    - i128::from(opening.lmd) - max_spend * price - other_credit;
                i64::try_from((need.max(0) + long_bonus - 1) / long_bonus).ok()
            }).flatten();
            let force_legacy_here = all_premiums_required.then(|| long.legacy_premium_terminal_cap.as_ref()).flatten()
                .filter(|(_, cap, _)| long.full_orders.get(1).is_some_and(|final_full| cap < final_full))
                .map(|(slot, _, _)| slot.as_str());
            let mut stations = BTreeSet::new();
            for room in model.rooms.iter().filter(|r| r.kind == "TRADING") {
                if force_legacy_here.is_some_and(|slot| slot != room.id) { continue; }
                let queues_fit = long.new_in_station(&mut state, &room.id, first.start, duration)
                    .is_none_or(|n| i128::from(n) >= covers);
                let crew_fits = synthetic.as_ref().is_none_or(|chosen| {
                    let start = state.get_i64(&["building", "rooms", "TRADING", &room.id, "lastUpdateTime"]);
                    let old = state.get_f64(&["building", "rooms", "TRADING", &room.id, "buff", "speed"]);
                    if start.is_none_or(|time| time < first.start) { return true; }
                    let prior = room_ids(&mut state, &room.id);
                    let incoming = long.required_locked_opening_work(&mut state, &room.id, first.start);
                    old.and_then(|speed| long.crew_new_long_cap_after_incoming(&prior, chosen, speed, duration, incoming))
                        .is_none_or(|n| i128::from(n) >= covers)
                });
                let warmup_fits = !holder_can_trade || !queues_fit || !crew_fits || clock.as_ref().is_none_or(|clock| {
                    let permitted = |id| permits_trade(&id) && pool.binary_search(&id).is_ok();
                    center_base.and_then(|base| long.station_new_premiums_with_required_center(
                        clock, &mut state, &room.id, needed_premiums, permitted, base))
                        .or_else(|| long.possible_station_new_premiums(clock, &mut state, &room.id, needed_premiums, permitted))
                        .is_none_or(|count| count >= needed_premiums)
                });
                if holder_can_trade && queues_fit && crew_fits && warmup_fits { stations.insert(room.id.clone()); }
            }
            // 首班溢价达到上限时必须取得交接单，留在原站还须承担该单的全部工时。
            let second = &shifts[1];
            let durations = [first.end - first.start, second.end - second.start];
            let cannot_keep_second = if covers == i128::from(first_full) {
                stations.iter().filter(|id| {
                    long.cannot_keep_first_premium_station(&mut state, id, first.start, durations)
                }).cloned().collect()
            } else { BTreeSet::new() };
            required.first_premium = Some(super::super::gold_requirement::OpeningPremium {
                holder: long.holder, stations, cannot_keep_second,
                first_new_required: i64::try_from(covers).ok()?,
                requires_fresh_boundary_lock: covers == i128::from(first_full) && long.first_synchronized_ids.is_some(),
                must_earn_legacy_first: force_legacy_here.is_some(),
                legacy_coupon_floor,
                busy_manufacturers: manufacturers,
                // If losing even one first-visit premium misses the target, losing
                // an equally priced second-visit full premium misses it too.
                final_new_required: (covers == i128::from(first_full))
                    .then(|| long.full_orders.get(1).copied()).flatten().filter(|n| *n > 0),
            });
        }
        Some(required)
    }

    /// 联合检查所有制造站与贸易站，避免两边同时占用同一干员。
    pub(in super::super) fn joint_first_trade_factory_footprints(
        &self, model: &Model<'_>, node: &Node, shifts: &[Shift], pool: &[i64],
        gold: &super::super::gold_requirement::GoldRequirement,
        deadline: Option<std::time::Instant>,
    ) -> Option<Vec<Vec<i64>>> {
        let [shift, terminal] = shifts else { return None; };
        if shift.end != terminal.start { return None; }
        let roles = gold.station_roles.as_ref()?;
        let opening = gold.first_premium.as_ref()?;
        let long = self.long_orders.as_ref()?;
        if !shift.can_plan() || !shift.visit_at_end || !long.trade_candidates_known(pool) { return None; }
        let mut state = node.state.fork();
        let force_carry = opening.requires_fresh_boundary_lock
            || (opening.final_new_required.is_some()
                && long.last_whole_work_cannot_replace_carry(terminal.end.checked_sub(terminal.start)?));
        let mut required_makers = gold.indispensable_workers();
        if gold.min_hunters == gold.hunters.len() { required_makers.extend(&gold.hunters); }
        let center_candidates = pool.iter().copied().filter(|id| *id != opening.holder && !required_makers.contains(id))
            .collect::<Vec<_>>();
        let control_base = rules::room::speed::trade_opening_base_with_required_center(
            model.package, &mut state, &center_candidates, gold.controller);
        let trade_free = |id| id != gold.controller && !required_makers.contains(&id);
        let relevant = roles.values().flat_map(|ids| ids.iter().copied()).collect::<BTreeSet<_>>();
        let mut possible = BTreeSet::new();
        let legacy = long.legacy_premium_terminal_cap.as_ref()
            .zip(long.full_orders.get(1)).filter(|((_, cap, _), last)| cap < *last);
        let mut disjunction = Vec::new();
        if let Some((required, ((legacy_slot, _, _), &last))) = opening.legacy_coupon_floor.zip(legacy) {
            let first = *long.full_orders.first()?;
            // Without earning the legacy premium in visit one, the last
            // visit can earn either all its fresh premiums OR its legacy
            // premium plus at most one fewer fresh one. Earning it early
            // gains a separate credit, but requires that station and mode.
            disjunction.extend(legacy_coupon_first_cases(required, last, first,
                opening.first_new_required, opening.must_earn_legacy_first)?
                .into_iter().map(|(n, carry, early)| (n, carry, early.then_some(legacy_slot.as_str()))));
        } else {
            let early = long.legacy_premium_terminal_cap.as_ref()
                .filter(|_| opening.must_earn_legacy_first).map(|(slot, _, _)| slot.as_str());
            disjunction.push((opening.first_new_required, force_carry, early));
        }
        for (need, carry, early_slot) in disjunction {
            if super::super::expired(deadline) { return None; }
            let mut clock = long.crew_order_clock_after_paying_premiums(
                &mut state, shift.start, shift.end.checked_sub(shift.start)?, need,
                control_base, trade_free)?;
            if early_slot.is_some() { long.require_legacy_premium_mode(&mut clock); }
            for slot in &opening.stations {
                if early_slot.is_some_and(|only| only != slot) { continue; }
                if super::super::expired(deadline) { return None; }
                let catalog = long.crew_seat_catalog(&clock, &mut state, slot)?;
                possible.extend(long.opening_trade_factory_footprints(&clock, slot, &catalog, need,
                    carry, control_base, || super::super::expired(deadline),
                    |id| trade_free(id) && pool.binary_search(&id).is_ok(),
                    |id| relevant.contains(&id))?);
                if possible.contains(&vec![]) { return Some(vec![vec![]]); }
            }
        }
        let mut result = Vec::<Vec<i64>>::new();
        let mut memo = BTreeMap::new();
        let empty: [Vec<i64>; 3] = Default::default();
        let mut possible = possible.into_iter().collect::<Vec<_>>();
        possible.sort_unstable_by_key(Vec::len);
        for reserved in possible {
            // A strictly smaller feasible footprint relaxes every Gold
            // prefix the larger footprint could satisfy. This does not
            // choose a replacement for any actual Trade actions.
            if result.iter().any(|known| known.iter().all(|id| reserved.contains(id))) { continue; }
            if super::super::expired(deadline) { return None; }
            let feasible = gold.packing_key_excluding(&empty, &reserved).is_none_or(|key| {
                *memo.entry(key.clone()).or_insert_with(|| gold.packing_can_finish(&key))
            });
            if feasible { result.push(reserved); }
        }
        Some(result)
    }

    /// 辅助房操作只能调走贸易站成员。转岗中的持有者可能同时出现在多站的乐观阵容里，须取各站最大值。
    pub(super) fn fixed_opening_trade_premiums(
        &self, model: &Model<'_>, state: &mut PlayerState, shift: Shift, actions: &[Action],
    ) -> Option<i64> {
        let bound = self.long_orders.as_ref()?;
        bound.first_synchronized_ids?;
        if model.options.uses_drones_or_orundum() {
            return None;
        }
        super::super::trade_opening::TradeOpening::capture(state, bound.holder, 1, shift)?;
        let actual = state.object_keys(&["building","rooms","TRADING"])?;
        let sites = model.rooms.iter().filter(|r| r.kind == "TRADING").collect::<Vec<_>>();
        if sites.iter().any(|r| !r.auto_assignment) || actual.iter().map(String::as_str).collect::<BTreeSet<_>>()
            != sites.iter().map(|r| r.id.as_str()).collect::<BTreeSet<_>>() { return None; }
        let duration = shift.end.checked_sub(shift.start)?;
        let mut best = 0;
        for site in sites {
            let prior = room_ids(state, &site.id);
            let desired = actions.iter().find_map(|action| match action {
                Action::Assign(room, crew) if room == &site.id => Some(crew.as_slice()),
                _ => None,
            }).unwrap_or(&prior);
            if !desired.contains(&bound.holder) { continue; }
            let old = state.get_f64(&["building","rooms","TRADING",&site.id,"buff","speed"])?;
            let work = bound.required_locked_opening_work(state, &site.id, shift.start);
            // Unknown for ANY possible holder station fails the cap open.
            best = best.max(bound.crew_new_long_cap_after_incoming(&prior, desired, old, duration, work)?);
        }
        Some(best)
    }
}
