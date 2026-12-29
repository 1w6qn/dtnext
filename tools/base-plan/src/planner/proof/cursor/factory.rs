use super::*;

pub(super) type Floor<'a> = (i64, usize, &'a work::Work);

#[derive(Default)]
pub(super) struct Factories<'a> {
    limits: Option<(&'a [i64], &'a work::Work)>,
    pairs: Option<FactoryPairs<'a>>,
    start: i64,
    final_frame: bool,
    packed: [Vec<i64>; 3],
    complete: usize,
    pub(super) fixed_before_trade: usize,
    pub(super) fixed_makers: Vec<(String, usize, Vec<i64>)>,
}

impl<'a> Factories<'a> {
    pub(super) fn new(
        limits: Option<(&'a [i64], &'a work::Work)>,
        pairs: Option<FactoryPairs<'a>>,
        start: i64,
        final_frame: bool,
    ) -> Self {
        Self {
            limits,
            pairs,
            start,
            final_frame,
            ..Self::default()
        }
    }

    pub(super) fn floor(&self, room: &Roster) -> Option<Floor<'a>> {
        if !room.manufacturing {
            return None;
        }
        let (row, work) = self.limits?;
        let station = work.factory_index(&room.id)?;
        Some((*row.get(station)?, station, work))
    }

    fn no_pairs(&self) -> bool {
        self.pairs
            .as_ref()
            .is_some_and(|pairs| pairs.compatible == 0)
    }
}

impl Staffing<'_> {
    pub(super) fn check_packing(
        &mut self,
        room: &Roster,
        team: &[i64],
        left: usize,
    ) -> Attempt<()> {
        if !room.manufacturing || !self.search.joint_factory_pack || self.factories.complete >= 3 {
            return Ok(());
        }
        let req = self.gold.as_ref().expect("factory roles checked above").req;
        let known_index = req
            .production
            .as_ref()
            .and_then(|plan| plan.rooms.iter().position(|name| name == &room.id));
        let pos = known_index.unwrap_or(self.factories.complete);
        let factories = &mut self.factories.packed;
        factories[pos] = team.to_vec();
        let mut cached_pack = |key| {
            cached_bound(&mut self.cache.gold_packing_cache, key, 2048, |key| {
                req.packing_can_finish(key)
            })
        };
        let mut possible = req.packing_key(factories).is_none_or(&mut cached_pack);
        if let Some(rows) = req
            .first_trade_factory_footprints
            .as_ref()
            .filter(|_| possible)
        {
            possible = rows.iter().any(|reserved| {
                // 这里只固定制造站干员，无需同时确定贸易站的完整排班。
                if factories.iter().flatten().any(|id| reserved.contains(id)) {
                    return false;
                }
                rows.len() > 32
                    || reserved.is_empty()
                    || req
                        .packing_key_excluding(factories, reserved)
                        .is_none_or(&mut cached_pack)
            });
        }
        if !possible {
            self.prunes.gold_packing += 1;
            self.prunes.gold_role += 1;
            return Err(Skip::Advance(self.index));
        }
        if left == 0 {
            self.factories.complete += 1;
        }
        Ok(())
    }

    pub(super) fn check_partial_factory(
        &mut self,
        room: &Roster,
        team: &[i64],
        left: usize,
        floor: Option<Floor<'_>>,
    ) -> Attempt<()> {
        let Some((need, station, work)) =
            floor.filter(|(need, _, _)| *need > 0 || self.factories.pairs.is_some())
        else {
            return Ok(());
        };
        let pool = self.search.pool;
        let unknown = self.cache.unprofiled_factory_pool.get_or_insert_with(|| {
            pool.iter()
                .copied()
                .filter(|id| {
                    *id > 0
                        && work
                            .speed
                            .opening_member_rates
                            .get(id)
                            .is_none_or(Option::is_none)
                })
                .collect()
        });
        let Some(cap) = work.partial_opening_crew_peak(
            self.state,
            &room.id,
            team,
            left,
            self.factories.start,
            unknown,
            |id| {
                pool.binary_search(&id)
                    .is_ok_and(|pos| !self.used.contains(&pos))
            },
        ) else {
            return Ok(());
        };
        if let Some(pairs) = &mut self.factories.pairs {
            pairs.limit(station, cap);
        }
        if cap < need || self.factories.no_pairs() {
            if cap >= need {
                self.prunes.joint_factory_recipe += 1;
            }
            if self.factories.final_frame {
                self.prunes.final_factory_work += 1;
            } else {
                self.prunes.opening_factory_work += 1;
            }
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }

    pub(super) fn check_factories_with_control(
        &mut self,
        room: &Roster,
        team: &[i64],
    ) -> Attempt<()> {
        let makers = &self.factories.fixed_makers;
        if makers.len() != 3
            || !makers.iter().all(|(_, _, crew)| crew.len() == 3)
            || rules::accrue::building_clock(self.state) != Some(self.factories.start)
        {
            return Ok(());
        }
        let Some(((model, work, _), (row, _))) = self.search.trajectory.zip(self.factories.limits)
        else {
            return Ok(());
        };
        if row.len() != 3 || !row.iter().any(|&need| need > 0) {
            return Ok(());
        }
        let key = self.frozen_key();
        let base = cached_bound(&mut self.cache.fixed_control_bases, key, 64, |_| {
            rules::room::speed::conditioned_manufacture_opening_base(
                model.package,
                self.state,
                &room.id,
                team,
                3,
                &self.fixed_production,
            )
        });
        let Some(base) = base else {
            return Ok(());
        };
        let mut impossible = false;
        for (id, station, crew) in makers {
            let peak =
                work.crew_peak_with_fixed_control(self.state, id, crew, self.factories.start, base);
            if let Some(cap) = peak {
                impossible |= row.get(*station).is_some_and(|&need| cap < need);
                if let Some(pairs) = &mut self.factories.pairs {
                    pairs.observe(*station, cap);
                }
            }
        }
        if let Some(pairs) = &mut self.factories.pairs {
            pairs.filter_batches();
        }
        if impossible || self.factories.no_pairs() {
            self.prunes.joint_factory_recipe += 1;
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }

    pub(super) fn check_complete_factory(
        &mut self,
        room: &Roster,
        team: &[i64],
        floor: Option<Floor<'_>>,
    ) -> Attempt<()> {
        let Some((need, station, work)) =
            floor.filter(|(need, _, _)| *need > 0 || self.factories.pairs.is_some())
        else {
            return Ok(());
        };
        // 后续辅助房间的排班不影响当前新旧班组和开局状态给出的保守上界。
        let peak = match self.cache.opening_factory_peaks.get(&room.id) {
            Some((fixed, peak)) if fixed == team => *peak,
            _ => {
                let peak = work.opening_crew_peak(self.state, &room.id, team, self.factories.start);
                self.cache
                    .opening_factory_peaks
                    .insert(room.id.clone(), (team.to_vec(), peak));
                peak
            }
        };
        if let Some((cap, pairs)) = peak.zip(self.factories.pairs.as_mut()) {
            pairs.limit(station, cap);
        }
        let independently_too_slow = peak.is_some_and(|cap| cap < need);
        if independently_too_slow || self.factories.no_pairs() {
            if !independently_too_slow {
                self.prunes.joint_factory_recipe =
                    self.prunes.joint_factory_recipe.saturating_add(1);
            }
            let count = if self.factories.final_frame {
                &mut self.prunes.final_factory_work
            } else {
                &mut self.prunes.opening_factory_work
            };
            *count = count.saturating_add(1);
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }
}
