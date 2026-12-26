use super::*;
use candidates::Rank;
use gold_requirement::GoldRequirement;

mod factory;
mod roles;
mod trade;

#[derive(Default)]
pub(super) struct Cache {
    gold_packing_cache: BTreeMap<gold_requirement::GoldPackingKey, bool>,
    profiled_trade_pool: Option<bool>,
    trade_opening_clock: Option<Option<rules::trading::CrewOrderClock>>,
    trade_seat_catalog: BTreeMap<String, Option<rules::trading::CrewSeatCatalog>>,
    trade_after_factories: BTreeMap<Vec<usize>, bool>,
    trade_order_team_cap: BTreeMap<String, (Vec<i64>, Option<i64>)>,
    trade_clock_cut_by_teams: BTreeMap<(Vec<(String, Vec<i64>)>, i64, bool), bool>,
    opening_factory_peaks: BTreeMap<String, (Vec<i64>, Option<i64>)>,
    fixed_control_bases: BTreeMap<Vec<Vec<i64>>, Option<i64>>,
    fixed_trade_control_bases: BTreeMap<Vec<Vec<i64>>, Option<i64>>,
    unprofiled_factory_pool: Option<Vec<i64>>,
}

struct Search<'a> {
    pool: &'a [i64],
    cap: usize,
    trade_work: Option<(&'a rules::trading::LongOrderBound, i64, i64)>,
    trajectory: Option<(&'a Model<'a>, &'a work::Work, Option<Rank>)>,
    premium_crew: Option<(i64, i64)>,
    requires_fresh_boundary_lock: bool,
    trade_after_three_factories: bool,
    joint_factory_pack: bool,
}

struct Changes {
    existing: usize,
    necessary: usize,
    ceiling: Option<Rank>,
    local: Option<Rank>,
    incumbent: Option<Rank>,
}

impl Changes {
    fn blocked(&self) -> bool {
        self.incumbent.is_some_and(|reference| {
            self.ceiling
                .into_iter()
                .chain(self.local)
                .any(|upper| changes_upper(upper, self.existing, self.necessary) <= reference)
        })
    }
}

enum Skip {
    Exhausted,
    Advance(usize),
    Seek(usize, Option<usize>),
}

impl Skip {
    fn recipe_prefix(len: usize) -> Self {
        len.checked_sub(1).map_or(Self::Exhausted, Self::Advance)
    }
}

type Attempt<T> = std::result::Result<T, Skip>;

struct Staffing<'a> {
    search: &'a Search<'a>,
    state: &'a mut PlayerState,
    cache: &'a mut Cache,
    prunes: &'a mut Prunes,
    rooms: &'a [Roster],
    digits: &'a [usize],
    radix: &'a [usize],
    index: usize,
    used: BTreeSet<usize>,
    staff: Vec<Action>,
    changes: Changes,
    no_repeat_premium: Option<&'a (i64, String)>,
    final_premium: Option<roles::FinalSeats<'a>>,
    gold: Option<roles::OpeningSeats<'a>>,
    factories: factory::Factories<'a>,
    fixed_production: Vec<(String, Vec<i64>)>,
    fixed_premium_crew: Option<trade::PremiumCrew>,
}

impl Frame {
    pub(super) fn next_with_cursor(
        &mut self,
        pool: &[i64],
        cap: usize,
        capture: bool,
        trade_work: Option<(&rules::trading::LongOrderBound, i64, i64)>,
        trajectory: Option<(&Model<'_>, &work::Work, Option<candidates::Rank>)>,
        recipe_ranks: Option<&[Option<candidates::Rank>]>,
        deadline: Option<Instant>,
    ) -> Option<(Choice, Option<Vec<usize>>)> {
        let premium_crew = self.premium_crew();
        let requires_fresh_boundary_lock = self.requires_fresh_boundary_lock
            || self
                .opening_gold
                .as_ref()
                .and_then(|g| g.first_premium.as_ref())
                .is_some_and(|premium| premium.requires_fresh_boundary_lock);
        let factories_before_other_rooms =
            self.rooms.iter().take_while(|r| r.manufacturing).count();
        let joint_factory_count = self
            .rooms
            .iter()
            .take_while(|r| r.manufacturing && r.current.len() == 3)
            .count();
        let joint_factory_pack = joint_factory_count == 3
            && self.rooms.iter().filter(|r| r.manufacturing).count() == 3
            && self.opening_gold.as_ref().is_some_and(|req| {
                req.production.as_ref().is_none_or(|plan| {
                    self.rooms
                        .iter()
                        .filter(|r| r.manufacturing)
                        .all(|r| plan.rooms.contains(&r.id))
                })
            });
        let search = Search {
            pool,
            cap,
            trade_work,
            trajectory,
            premium_crew,
            requires_fresh_boundary_lock,
            trade_after_three_factories: self.choices_first && factories_before_other_rooms == 3,
            joint_factory_pack,
        };
        if self.opening_gold.as_ref().is_some_and(|req| {
            req.production_impossible
                || req
                    .first_trade_factory_footprints
                    .as_ref()
                    .is_some_and(Vec::is_empty)
                || req
                    .first_premium
                    .as_ref()
                    .is_some_and(|premium| premium.stations.is_empty())
        }) {
            self.prunes.premium_role += 1;
            self.prunes.gold_role += 1;
            self.done = true;
        }
        while !self.done {
            // 前缀跳过也可能超时，必须保留未访问的游标。
            if expired(deadline) {
                return None;
            }
            if self.outside_cell() {
                self.done = true;
                break;
            }
            match self.try_candidate(&search, recipe_ranks) {
                Ok((staff, index)) => return Some(self.finish_choice(staff, index, capture)),
                Err(Skip::Seek(index, next)) => self.seek_required_seat(index, next),
                Err(Skip::Advance(index)) => self.advance(index),
                Err(Skip::Exhausted) => self.done = true,
            }
        }
        None
    }

    fn try_candidate(
        &mut self,
        search: &Search<'_>,
        recipe_ranks: Option<&[Option<Rank>]>,
    ) -> Attempt<(Vec<Action>, usize)> {
        let (mask, changes) = self.recipe_prefix(search, recipe_ranks)?;
        let index = self.staff_offset();
        let final_premium = self
            .final_premium
            .as_ref()
            .map(|premium| roles::FinalSeats::new(premium, &self.rooms, &mut self.prunes))
            .transpose()?;
        let gold = self
            .opening_gold
            .as_ref()
            .map(|req| roles::OpeningSeats::new(req, &self.rooms));
        let limits = mask
            .and_then(|mask| {
                self.opening_factory_minimums
                    .as_ref()?
                    .get(mask)?
                    .as_deref()
            })
            .zip(search.trajectory.map(|(_, work, _)| work));
        let pairs = mask.and_then(|mask| {
            let rows = self.first_factory_pairs.as_ref()?.get(mask)?;
            if rows.len() > u32::BITS as usize {
                return None;
            }
            let projections = self
                .improvement_factory_pairs
                .as_ref()
                .and_then(|p| p.get(mask))
                .filter(|p| p.len() <= u32::BITS as usize)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let compatible = rows.iter().enumerate().fold(0_u32, |bits, (i, row)| {
                if row.is_some() {
                    bits | (1_u32 << i)
                } else {
                    bits
                }
            });
            Some(FactoryPairs {
                rows,
                projections,
                compatible,
                caps: [None; 3],
            })
        });
        let mut staffing = Staffing {
            search,
            state: &mut self.node.state,
            cache: &mut self.cursor_cache,
            prunes: &mut self.prunes,
            rooms: &self.rooms,
            digits: &self.digits,
            radix: &self.radix,
            index,
            used: BTreeSet::new(),
            staff: Vec::new(),
            changes,
            no_repeat_premium: self.no_repeat_premium.as_ref(),
            final_premium,
            gold,
            factories: factory::Factories::new(
                limits,
                pairs,
                self.work_interval_start,
                self.final_factory_frame,
            ),
            fixed_production: Vec::new(),
            fixed_premium_crew: None,
        };
        for room in &self.rooms {
            staffing.assign_room(room)?;
        }
        Ok((staffing.staff, staffing.index))
    }

    fn recipe_prefix(
        &mut self,
        search: &Search<'_>,
        recipe_ranks: Option<&[Option<Rank>]>,
    ) -> Attempt<(Option<usize>, Changes)> {
        let trajectory = search.trajectory;
        if let Some(recipes) = &self.gold_recipes {
            if recipes.impossible {
                self.prunes.gold_recipe = self.prunes.gold_recipe.saturating_add(1);
                return Err(Skip::Exhausted);
            }
            let invalid = recipes.axes.iter().find_map(|(axis, allowed)| {
                let digit = self.digits[*axis];
                (!allowed.contains(&digit)).then(|| (*axis, allowed.range(digit..).next().copied()))
            });
            if let Some((axis, next)) = invalid {
                self.prunes.gold_recipe = self.prunes.gold_recipe.saturating_add(1);
                return Err(Skip::Seek(axis, next));
            }
        }
        let active_mask = if self.final_recipe_ranks.is_some()
            || self.opening_factory_minimums.is_some()
            || recipe_ranks.is_some()
            || self.recipe_cases.is_some()
        {
            trajectory.and_then(|(model, work, _)| self.current_recipe_mask(model, work))
        } else {
            None
        };
        if let Some(((_, _, incumbent), bounds)) = trajectory
            .filter(|_| self.choices_first)
            .zip(self.final_recipe_ranks.as_ref())
        {
            let recipe_count = self.choices.len();
            if recipe_trajectory_blocked(bounds, active_mask, incumbent) {
                self.prunes.recipe_trajectory = self.prunes.recipe_trajectory.saturating_add(1);
                return Err(Skip::recipe_prefix(recipe_count));
            }
        }
        let rank_reference = trajectory.and_then(|(_, _, reference)| reference);
        let local_rank = active_mask.and_then(|i| {
            recipe_ranks
                .or_else(|| self.recipe_cases.as_ref().map(|c| c.ranks.as_slice()))?
                .get(i)
                .copied()
                .flatten()
        });
        // 非零策略和配方各占一次操作。调入干员还须在目标房执行换人。
        let necessary = if self.choices_first {
            self.digits[..self.choices.len()]
                .iter()
                .filter(|&&d| d != 0)
                .count()
        } else {
            0
        };
        let changes = Changes {
            existing: self.node.changes,
            necessary,
            ceiling: self.ceiling,
            local: local_rank,
            incumbent: rank_reference,
        };
        if self.choices_first && changes.blocked() {
            return Err(Skip::recipe_prefix(self.choices.len()));
        }
        Ok((active_mask, changes))
    }

    fn finish_choice(
        &mut self,
        mut staff: Vec<Action>,
        mut index: usize,
        capture: bool,
    ) -> (Choice, Option<Vec<usize>>) {
        let mut plan = Vec::new();
        let recipe_offset = if self.choices_first { 0 } else { index };
        for (i, row) in self.choices.iter().enumerate() {
            let digit = self.digits[recipe_offset + i];
            if digit != 0 {
                plan.push(row[digit - 1].clone());
            }
        }
        if !self.choices_first {
            index += self.choices.len();
        }
        staff.sort_unstable();
        plan.extend(staff);
        let mode = self.modes[self.digits[index]];
        let floor = self.floors[self.digits[index + 1]];
        let before = capture.then(|| self.digits.clone());
        self.advance(index + 1);
        (
            Choice {
                actions: plan,
                orundum_active: mode,
                delivery_floor: floor,
            },
            before,
        )
    }
}

impl Staffing<'_> {
    fn assign_room(&mut self, room: &Roster) -> Attempt<()> {
        let floor = self.factories.floor(room);
        let mut team = Vec::with_capacity(room.current.len());
        let mut changed = false;
        let mut forced_room_change = false;
        for (seat, &old) in room.current.iter().enumerate() {
            let digit = self.digits[self.index];
            self.check_required_seat(room, old, digit)?;
            let pick = Frame::roster_pick(old, digit);
            changed |= old != pick;
            if (pick != 0 && !self.used.insert(pick))
                || (changed && self.staff.len() >= self.search.cap)
            {
                return Err(Skip::Advance(self.index));
            }
            let id = self.search.pool[pick];
            if !forced_room_change && pick != 0 && pick != old {
                forced_room_change = true;
                self.changes.necessary += 1;
                if self.changes.blocked() {
                    return Err(Skip::Advance(self.index));
                }
            }
            let left = room.current.len() - seat - 1;
            self.check_roles(room, id, &team, left)?;
            team.push(id);
            self.check_packing(room, &team, left)?;
            if left > 0 {
                self.check_partial_trade(room, &team, left)?;
                self.check_partial_factory(room, &team, left, floor)?;
            } else {
                self.finish_room(room, &team, floor)?;
            }
            self.index += 1;
        }
        if changed {
            self.staff.push(Action::Assign(room.id.clone(), team));
        }
        Ok(())
    }

    fn finish_room(
        &mut self,
        room: &Roster,
        team: &[i64],
        floor: Option<factory::Floor<'_>>,
    ) -> Attempt<()> {
        if room.manufacturing {
            self.factories.fixed_before_trade += 1;
            // v4 的原始前缀先确定三座制造站，再枚举其他房间。
            if self.search.trade_after_three_factories && self.factories.fixed_before_trade <= 3 {
                self.check_trade_after_factories()?;
            }
        }
        if let Some((_, station, _)) = floor {
            self.factories
                .fixed_makers
                .push((room.id.clone(), station, team.to_vec()));
        }
        if room.production || room.control {
            self.fixed_production.push((room.id.clone(), team.to_vec()));
        }
        if room.control {
            self.check_trade_with_control(room, team)?;
            self.check_factories_with_control(room, team)?;
        }
        self.check_complete_factory(room, team, floor)?;
        self.check_premium_crew(room, team)?;
        if room.production && !room.manufacturing {
            self.check_fixed_trades()?;
        }
        Ok(())
    }

    fn frozen_key(&self) -> Vec<Vec<i64>> {
        self.fixed_production
            .iter()
            .map(|(_, crew)| crew.clone())
            .collect()
    }
}
