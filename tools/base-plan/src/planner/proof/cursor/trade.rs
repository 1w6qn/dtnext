use super::*;

pub(super) struct PremiumCrew {
    slot: String,
    initial: Vec<i64>,
    team: Vec<i64>,
    need: i64,
    old_speed: f64,
}

impl Staffing<'_> {
    pub(super) fn check_partial_trade(
        &mut self,
        room: &Roster,
        team: &[i64],
        left: usize,
    ) -> Attempt<()> {
        if !room.production || room.manufacturing {
            return Ok(());
        }
        let Some(((holder, need), (bound, start, seconds))) =
            self.search.premium_crew.zip(self.search.trade_work)
        else {
            return Ok(());
        };
        let pool = self.search.pool;
        if need <= 0
            || !team.contains(&holder)
            || !*self
                .cache
                .profiled_trade_pool
                .get_or_insert_with(|| bound.trade_candidates_known(pool))
        {
            return Ok(());
        }
        let old = room.opening_speed(self.state, start);
        let required_opening_roles = self
            .gold
            .as_ref()
            .filter(|_| self.final_premium.is_none())
            .map(|gold| gold.req);
        let available = |id| {
            pool.binary_search(&id)
                .is_ok_and(|pos| !self.used.contains(&pos))
                && required_opening_roles.is_none_or(|req| {
                    id != req.controller
                        && req
                            .first_premium
                            .as_ref()
                            .is_none_or(|p| !p.busy_manufacturers.contains(&id))
                })
        };
        let work_cap = old.and_then(|old| {
            let cap_team = bound.optimistic_holder_completion(team, left, available)?;
            let prior = room.current.iter().map(|&i| pool[i]).collect::<Vec<_>>();
            let incoming = bound.required_locked_opening_work(self.state, &room.id, start);
            bound.crew_new_long_cap_after_incoming(&prior, &cap_team, old, seconds, incoming)
        });
        if work_cap.is_some_and(|peak| peak < need) {
            self.prunes.premium_crew_work += 1;
            return Err(Skip::Advance(self.index));
        }
        if old.is_some() {
            let clock = self
                .cache
                .trade_opening_clock
                .get_or_insert_with(|| bound.crew_order_clock(self.state, start, seconds));
            let cap = clock.as_ref().and_then(|clock| {
                let catalog = self
                    .cache
                    .trade_seat_catalog
                    .entry(room.id.clone())
                    .or_insert_with(|| bound.crew_seat_catalog(clock, self.state, &room.id));
                bound.partial_warm_holder_cap(
                    clock,
                    &room.id,
                    catalog.as_ref()?,
                    team,
                    need,
                    available,
                )
            });
            if cap.is_some_and(|cap| cap < need) {
                self.prunes.premium_crew_order += 1;
                return Err(Skip::Advance(self.index));
            }
        }
        Ok(())
    }

    pub(super) fn check_trade_after_factories(&mut self) -> Attempt<()> {
        let requirement = self
            .final_premium
            .as_ref()
            .map(|seats| {
                let (_, need, stations) = seats.premium;
                (*need, stations, None)
            })
            .or_else(|| {
                let req = self.gold.as_ref()?.req;
                let premium = req.first_premium.as_ref()?;
                Some((
                    premium.first_new_required,
                    &premium.stations,
                    Some(req.controller),
                ))
            });
        let Some(((need, stations, reserved_center), (bound, start, seconds))) =
            requirement.zip(self.search.trade_work)
        else {
            return Ok(());
        };
        let pool = self.search.pool;
        if need <= 0
            || stations.is_empty()
            || !*self
                .cache
                .profiled_trade_pool
                .get_or_insert_with(|| bound.trade_candidates_known(pool))
        {
            return Ok(());
        }
        let taken = self.used.iter().copied().collect::<Vec<_>>();
        let known = self.cache.trade_after_factories.get(&taken).copied();
        let always_makers = self
            .gold
            .as_ref()
            .map(|gold| gold.req)
            .filter(|r| r.min_hunters == r.hunters.len())
            .map(|r| &r.hunters);
        let impossible = known.unwrap_or_else(|| {
            let clock = self
                .cache
                .trade_opening_clock
                .get_or_insert_with(|| bound.crew_order_clock(self.state, start, seconds));
            let Some(clock) = clock.as_ref() else {
                return false;
            };
            let allowed = |id| {
                Some(id) != reserved_center
                    && always_makers.is_none_or(|workers| !workers.contains(&id))
                    && pool
                        .binary_search(&id)
                        .is_ok_and(|pos| !self.used.contains(&pos))
            };
            stations.iter().all(|slot| {
                let catalog = self
                    .cache
                    .trade_seat_catalog
                    .entry(slot.clone())
                    .or_insert_with(|| bound.crew_seat_catalog(clock, self.state, slot));
                catalog
                    .as_ref()
                    .and_then(|roles| {
                        bound.partial_warm_holder_cap(clock, slot, roles, &[], need, allowed)
                    })
                    .is_some_and(|cap| cap < need)
            })
        });
        if self.cache.trade_after_factories.len() >= 128 {
            self.cache.trade_after_factories.clear();
        }
        self.cache.trade_after_factories.insert(taken, impossible);
        if impossible {
            self.prunes.premium_crew_order += 1;
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }

    pub(super) fn check_trade_with_control(&mut self, room: &Roster, team: &[i64]) -> Attempt<()> {
        let (Some(crew), Some((bound, start, seconds)), Some((model, _, _))) = (
            self.fixed_premium_crew.as_ref(),
            self.search.trade_work,
            self.search.trajectory,
        ) else {
            return Ok(());
        };
        if crew.need <= 0 || rules::accrue::building_clock(self.state) != Some(start) {
            return Ok(());
        }
        let key = self.frozen_key();
        let base = cached_bound(&mut self.cache.fixed_trade_control_bases, key, 64, |_| {
            rules::room_speed::conditioned_trade_opening_base(
                model.package,
                self.state,
                &room.id,
                team,
                &self.fixed_production,
            )
        });
        let Some(base) = base else {
            return Ok(());
        };
        let clock = self
            .cache
            .trade_opening_clock
            .get_or_insert_with(|| bound.crew_order_clock(self.state, start, seconds));
        let cap = clock.as_ref().and_then(|clock| {
            bound.crew_orders_with_control_base(
                clock,
                self.state,
                &crew.slot,
                &crew.initial,
                &crew.team,
                crew.old_speed,
                base,
                self.search.requires_fresh_boundary_lock,
            )
        });
        if cap.is_some_and(|cap| cap < crew.need) {
            self.prunes.premium_crew_order += 1;
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }

    pub(super) fn check_premium_crew(&mut self, room: &Roster, team: &[i64]) -> Attempt<()> {
        let Some(((holder, need), (bound, start, seconds))) =
            self.search.premium_crew.zip(self.search.trade_work)
        else {
            return Ok(());
        };
        if !team.contains(&holder) {
            return Ok(());
        }
        let old = room.opening_speed(self.state, start);
        let prior: Vec<i64> = room.current.iter().map(|&i| self.search.pool[i]).collect();
        let incoming = bound.required_locked_opening_work(self.state, &room.id, start);
        let work_too_low = old
            .and_then(|speed| {
                bound.crew_new_long_cap_after_incoming(&prior, team, speed, seconds, incoming)
            })
            .is_some_and(|jobs| jobs < need);
        let orders_too_low = !work_too_low
            && need > 0
            && old.is_some_and(|speed| {
                let clock = self
                    .cache
                    .trade_opening_clock
                    .get_or_insert_with(|| bound.crew_order_clock(self.state, start, seconds));
                let cap = match self.cache.trade_order_team_cap.get(&room.id) {
                    Some((fixed, cap)) if fixed == team => *cap,
                    _ => {
                        let cap = clock.as_ref().and_then(|clock| {
                            bound.crew_orders_at_most_with_boundary(
                                clock,
                                self.state,
                                &room.id,
                                &prior,
                                team,
                                speed,
                                self.search.requires_fresh_boundary_lock,
                            )
                        });
                        self.cache
                            .trade_order_team_cap
                            .insert(room.id.clone(), (team.to_vec(), cap));
                        cap
                    }
                };
                cap.is_some_and(|jobs| jobs < need)
            });
        if let Some(old_speed) = old {
            self.fixed_premium_crew = Some(PremiumCrew {
                slot: room.id.clone(),
                initial: prior,
                team: team.to_vec(),
                need,
                old_speed,
            });
        }
        if work_too_low || orders_too_low {
            self.prunes.premium_crew_order += usize::from(orders_too_low);
            self.prunes.premium_crew_work = self.prunes.premium_crew_work.saturating_add(1);
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }

    pub(super) fn check_fixed_trades(&mut self) -> Attempt<()> {
        // 订单时钟要求所有站点已在 O_GOLD，此时 TradeGold 操作不会重置站点。
        if !self.search.trajectory.is_some_and(|(m, _, _)| {
            m.options.orundum.is_none()
                && m.options.max_drones == 0
                && !m.options.drain_natural_drones
        }) {
            return Ok(());
        }
        let (Some(crew), Some((bound, start, seconds))) =
            (self.fixed_premium_crew.as_ref(), self.search.trade_work)
        else {
            return Ok(());
        };
        let sites = self
            .rooms
            .iter()
            .filter(|r| r.production && !r.manufacturing)
            .map(|r| r.id.as_str())
            .collect::<BTreeSet<_>>();
        let fixed = self
            .fixed_production
            .iter()
            .filter(|(name, _)| sites.contains(name.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if fixed.len() != sites.len() {
            return Ok(());
        }
        let key = (fixed, crew.need, self.search.requires_fresh_boundary_lock);
        let excludes = cached_bound(&mut self.cache.trade_clock_cut_by_teams, key, 64, |key| {
            let Some(clock) =
                bound.crew_order_clock_with_trade_rosters(self.state, start, seconds, Some(&key.0))
            else {
                return false;
            };
            let mut insufficient = |clock: &rules::trading::CrewOrderClock, carry, need| {
                bound
                    .crew_orders_at_most_with_boundary(
                        clock,
                        self.state,
                        &crew.slot,
                        &crew.initial,
                        &crew.team,
                        crew.old_speed,
                        carry,
                    )
                    .is_some_and(|cap| cap < need)
            };
            if insufficient(&clock, self.search.requires_fresh_boundary_lock, crew.need) {
                return true;
            }
            self.gold
                .as_ref()
                .and_then(|gold| gold.req.first_premium.as_ref())
                .and_then(|opening| {
                    envelope::legacy_cases_for_fixed_station(opening, bound, &crew.slot)
                })
                .is_some_and(|cases| {
                    cases.into_iter().all(|(needed, carry, early)| {
                        let mut case_clock = clock.clone();
                        if early {
                            bound.require_legacy_premium_mode(&mut case_clock);
                        }
                        insufficient(&case_clock, carry, needed)
                    })
                })
        });
        if excludes {
            self.prunes.premium_crew_order += 1;
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }
}
