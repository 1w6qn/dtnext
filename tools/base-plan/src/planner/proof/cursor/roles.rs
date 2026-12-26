use super::*;

pub(super) struct FinalSeats<'a> {
    pub(super) premium: &'a FinalPremium,
    left: usize,
    found: bool,
}

impl<'a> FinalSeats<'a> {
    pub(super) fn new(
        premium: &'a FinalPremium,
        rooms: &[Roster],
        prunes: &mut Prunes,
    ) -> Attempt<Self> {
        let left = rooms
            .iter()
            .filter(|r| premium.2.contains(&r.id))
            .map(|r| r.current.len())
            .sum();
        if left == 0 {
            prunes.premium_role = prunes.premium_role.saturating_add(1);
            return Err(Skip::Exhausted);
        }
        Ok(Self {
            premium,
            left,
            found: false,
        })
    }

    fn impossible_after(&mut self, room: &Roster, id: i64) -> bool {
        let (holder, _, stations) = self.premium;
        let allowed = stations.contains(&room.id);
        if allowed {
            self.left -= 1;
            self.found |= id == *holder;
        }
        (!allowed && id == *holder) || (!self.found && self.left == 0)
    }
}

pub(super) struct OpeningSeats<'a> {
    pub(super) req: &'a GoldRequirement,
    hunters_needed: usize,
    factory_left: usize,
    control_left: usize,
    controller_found: bool,
    premium_left: usize,
    premium_found: bool,
}

impl<'a> OpeningSeats<'a> {
    pub(super) fn new(req: &'a GoldRequirement, rooms: &[Roster]) -> Self {
        let across = |kind: fn(&Roster) -> bool| {
            rooms
                .iter()
                .filter(|r| kind(r))
                .map(|r| r.current.len())
                .sum::<usize>()
        };
        let premium_seats = req.first_premium.as_ref().map_or(0, |prem| {
            rooms
                .iter()
                .filter(|r| prem.stations.contains(&r.id))
                .map(|r| r.current.len())
                .sum()
        });
        Self {
            req,
            hunters_needed: req.min_hunters,
            factory_left: across(|r| r.manufacturing),
            control_left: across(|r| r.control),
            controller_found: false,
            premium_left: premium_seats,
            premium_found: req.first_premium.is_none(),
        }
    }

    fn required_seat(
        &self,
        room: &Roster,
        pick: impl Fn(i64) -> Option<usize>,
    ) -> Option<(Option<usize>, bool)> {
        if room.manufacturing && self.hunters_needed > 0 && self.hunters_needed == self.factory_left
        {
            Some((
                self.req.hunters.iter().filter_map(|&id| pick(id)).min(),
                false,
            ))
        } else if room.control && self.control_left == 1 && !self.controller_found {
            Some((pick(self.req.controller), false))
        } else if self.premium_left == 1 && !self.premium_found {
            self.req
                .first_premium
                .as_ref()
                .filter(|prem| prem.stations.contains(&room.id))
                .map(|prem| (pick(prem.holder), true))
        } else {
            None
        }
    }

    fn place(&mut self, room: &Roster, id: i64) -> (bool, bool) {
        if room.manufacturing {
            self.factory_left -= 1;
            if self.req.hunters.contains(&id) {
                self.hunters_needed = self.hunters_needed.saturating_sub(1);
            }
        }
        if room.control {
            self.control_left -= 1;
            self.controller_found |= id == self.req.controller;
        }
        let wrong_premium = self.req.first_premium.as_ref().is_some_and(|prem| {
            let allowed = prem.stations.contains(&room.id);
            if allowed {
                self.premium_left -= 1;
                self.premium_found |= id == prem.holder;
            }
            !allowed && id == prem.holder
        });
        let premium_impossible = wrong_premium || (!self.premium_found && self.premium_left == 0);
        let must_manufacture = self
            .req
            .first_premium
            .as_ref()
            .is_some_and(|p| p.busy_manufacturers.contains(&id));
        let impossible = self.hunters_needed > self.factory_left
            || (!self.controller_found && self.control_left == 0)
            || (!room.control && id == self.req.controller)
            || (!room.manufacturing && must_manufacture)
            || premium_impossible;
        (impossible, premium_impossible)
    }
}

impl Staffing<'_> {
    pub(super) fn check_required_seat(
        &mut self,
        room: &Roster,
        old: usize,
        digit: usize,
    ) -> Attempt<()> {
        let pool = self.search.pool;
        if room.manufacturing {
            if let Some(domain) = self
                .gold
                .as_ref()
                .and_then(|gold| gold.req.station_roles.as_ref()?.get(&room.id))
            {
                let candidate_pick = |d| Frame::roster_pick(old, d);
                if !domain.contains(&pool[candidate_pick(digit)]) {
                    let next = ((digit + 1)..self.radix[self.index]).find(|&d| {
                        let pick = candidate_pick(d);
                        (pick == 0 || !self.used.contains(&pick)) && domain.contains(&pool[pick])
                    });
                    self.prunes.gold_packing += 1;
                    self.prunes.gold_role += 1;
                    return Err(Skip::Seek(self.index, next));
                }
            }
        }
        let pick = |id| Frame::required_seat_digit(pool, &self.used, id, old, digit);
        let deadline = self
            .gold
            .as_ref()
            .and_then(|gold| gold.required_seat(room, pick));
        if let Some((target, premium)) = deadline.filter(|(target, _)| *target != Some(digit)) {
            self.prunes.gold_role = self.prunes.gold_role.saturating_add(1);
            if premium {
                self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
            }
            return Err(Skip::Seek(self.index, target));
        }
        if let Some(seats) = &self.final_premium {
            let (holder, _, stations) = seats.premium;
            if seats.left == 1 && !seats.found && stations.contains(&room.id) {
                let target = pick(*holder);
                if target != Some(digit) {
                    self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
                    return Err(Skip::Seek(self.index, target));
                }
            }
        }
        Ok(())
    }

    pub(super) fn check_roles(
        &mut self,
        room: &Roster,
        id: i64,
        team: &[i64],
        left: usize,
    ) -> Attempt<()> {
        if self
            .no_repeat_premium
            .is_some_and(|(holder, slot)| *holder == id && slot == &room.id)
        {
            self.prunes.repeat_premium = self.prunes.repeat_premium.saturating_add(1);
            return Err(Skip::Advance(self.index));
        }
        if self
            .final_premium
            .as_mut()
            .is_some_and(|seats| seats.impossible_after(room, id))
        {
            self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
            return Err(Skip::Advance(self.index));
        }
        let Some(gold) = &mut self.gold else {
            return Ok(());
        };
        let (impossible, premium_impossible) = gold.place(room, id);
        let slow = room.manufacturing
            && !gold
                .req
                .factory_can_reach(team.iter().copied().chain([id]), left, |id| {
                    self.search
                        .pool
                        .binary_search(&id)
                        .is_ok_and(|position| !self.used.contains(&position))
                });
        if impossible || slow {
            self.prunes.gold_role = self.prunes.gold_role.saturating_add(1);
            if premium_impossible {
                self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
            }
            return Err(Skip::Advance(self.index));
        }
        Ok(())
    }
}
