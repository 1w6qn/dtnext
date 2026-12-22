mod gold_requirement {
    //! 赤金需求只给出首班排班的必要条件。
    use super::*;

    /// 首班给定后，末班仍须覆盖的最少生产量。
    #[derive(Clone)]
    pub(super) struct GoldBatchNeed {
        pub(super) rooms: [String; 3],
        pub(super) min_rate: [i64; 3],
        pub(super) credit: [i128; 3],
        pub(super) bars: i64,
        pub(super) first_seconds: i64,
        pub(super) unit: i128,
        pub(super) second_room_work: i128,
        pub(super) second_layout_work: i128,
    }

    impl GoldBatchNeed {
        fn possible(&self, rates: [i64; 3]) -> bool {
            if self.unit <= 0
                || self.bars <= 0
                || self.first_seconds <= 0
                || self.second_room_work < 0
                || self.second_layout_work < 0
                || rates.iter().any(|&rate| rate < 0)
            {
                return true;
            }
            let mut free = 0;
            let mut seats = 0;
            let mut marginal = Vec::new();
            for (i, rate) in rates.into_iter().enumerate() {
                let first =
                    (i128::from(rate) + 1) * i128::from(self.first_seconds) + self.credit[i];
                if first < 0 {
                    return true;
                }
                let affordable = first / self.unit;
                let limit = (first + self.second_room_work) / self.unit;
                free += affordable;
                seats += limit;
                if limit > affordable {
                    marginal.push(self.unit - first % self.unit);
                }
            }
            let required = i128::from(self.bars);
            if seats < required {
                return false;
            }
            let mut left = (required - free).max(0);
            marginal.sort_unstable();
            let mut paid = 0;
            for rate in marginal {
                if left == 0 {
                    break;
                }
                paid += rate;
                left -= 1;
            }
            // After the first partial batch of each station, all remaining
            // units cost the same. The total station cap already lets them fit.
            paid + left * self.unit <= self.second_layout_work
        }
    }

    #[derive(Clone)]
    pub(super) struct GoldRequirement {
        pub(super) controller: i64,
        pub(super) hunters: BTreeSet<i64>,
        pub(super) min_hunters: usize,
        pub(super) first_rate: i64,
        pub(super) first_premium: Option<OpeningPremium>,
        pub(super) production: Option<GoldBatchNeed>,
        historical_first_rates: Option<[i64; 3]>,
        pub(super) production_impossible: bool,
        pub(super) paid_trade_work: Option<[i64; 2]>,
        pub(super) first_trade_factory_footprints: Option<Vec<Vec<i64>>>,
        pub(super) station_roles: Option<BTreeMap<String, BTreeSet<i64>>>,
        pub(super) paid_trade_work_unavailable: Option<&'static str>,
        workers: BTreeMap<i64, (i64, bool)>,
        ranked: [Vec<(i64, i64)>; 2],
        base: i64,
        ordinary: i64,
        hunt: i64,
        hunt_per: i64,
        hunt_cap: i64,
    }

    #[derive(Clone)]
    pub(super) struct OpeningPremium {
        pub(super) holder: i64,
        pub(super) stations: BTreeSet<String>,
        pub(super) cannot_keep_second: BTreeSet<String>,
        pub(super) final_new_required: Option<i64>,
        pub(super) first_new_required: i64,
        pub(super) requires_fresh_boundary_lock: bool,
        pub(super) must_earn_legacy_first: bool,
        pub(super) legacy_coupon_floor: Option<i64>,
        pub(super) busy_manufacturers: BTreeSet<i64>,
    }

    impl OpeningPremium {
        pub(super) fn repeat_ban(&self, state: &mut PlayerState) -> Option<(i64, String)> {
            self.cannot_keep_second
                .iter()
                .find(|slot| room_ids(state, slot).contains(&self.holder))
                .map(|slot| (self.holder, slot.clone()))
        }
    }

    #[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
    pub(super) struct GoldPackingKey {
        room_base: [(i64, usize); 3],
        left: [usize; 3],
        workers: Vec<(i64, bool)>,
    }

    impl GoldRequirement {
        /// 三个制造站的剩余席位须分配不同干员，并共用同一个猎人总数。
        pub(super) fn factory_prefixes_can_pack(&self, fixed: &[Vec<i64>; 3]) -> bool {
            self.factory_prefixes_excluding(fixed, None)
        }

        pub(super) fn indispensable_workers(&self) -> BTreeSet<i64> {
            // 共九个席位，同类排名九名以外的干员总有未被占用且不更慢的候补。
            let empty: [Vec<i64>; 3] = Default::default();
            self.ranked
                .iter()
                .flat_map(|group| group.iter().take(9))
                .filter_map(|&(id, _)| {
                    (!self.factory_prefixes_excluding(&empty, Some(id))).then_some(id)
                })
                .collect()
        }

        fn factory_prefixes_excluding(&self, fixed: &[Vec<i64>; 3], forbid: Option<i64>) -> bool {
            self.packing_key_excluding(fixed, forbid.as_slice())
                .as_ref()
                .is_none_or(|key| self.packing_can_finish(key))
        }

        /// 逐个固定候选干员，只排除无法满足联合产量的站位。
        pub(super) fn build_station_roles(
            &self,
            pool: &[i64],
            deadline: Option<std::time::Instant>,
        ) -> Option<BTreeMap<String, BTreeSet<i64>>> {
            if self.production_impossible
                || pool
                    .iter()
                    .any(|id| *id > 0 && !self.workers.contains_key(id))
            {
                return None;
            }
            let plan = self.production.as_ref()?;
            let mut proved = BTreeMap::new();
            let mut memo = BTreeMap::new();
            let mut fixed: [Vec<i64>; 3] = Default::default();
            for (i, room) in plan.rooms.iter().enumerate() {
                let mut permitted = BTreeSet::new();
                for &id in pool {
                    if id == self.controller {
                        continue;
                    }
                    if super::expired(deadline) {
                        return None;
                    }
                    fixed[i] = vec![id];
                    let can_make = self.packing_key(&fixed).is_none_or(|key| {
                        *memo
                            .entry(key.clone())
                            .or_insert_with(|| self.packing_can_finish(&key))
                    });
                    if can_make {
                        permitted.insert(id);
                    }
                }
                fixed[i].clear();
                proved.insert(room.clone(), permitted);
            }
            (!super::expired(deadline)).then_some(proved)
        }

        /// 该键只用于松弛问题，不能据此合并实际干员或座位。
        pub(super) fn packing_key(&self, fixed: &[Vec<i64>; 3]) -> Option<GoldPackingKey> {
            self.packing_key_excluding(fixed, &[])
        }

        pub(super) fn packing_key_excluding(
            &self,
            fixed: &[Vec<i64>; 3],
            forbid: &[i64],
        ) -> Option<GoldPackingKey> {
            let mut room_base = [(0_i64, 0_usize); 3];
            let mut left = [0_usize; 3];
            for (i, current) in fixed.iter().enumerate() {
                left[i] = 3_usize.checked_sub(current.len())?;
                for person in current.iter().filter(|&&id| id > 0) {
                    let &(gain, hunter) = self.workers.get(person)?;
                    room_base[i].0 = room_base[i].0.saturating_add(gain);
                    room_base[i].1 += usize::from(hunter);
                }
            }
            let seats: usize = left.iter().sum();
            let fixed_ids: BTreeSet<_> = fixed
                .iter()
                .flat_map(|row| row.iter().copied())
                .filter(|&id| id > 0)
                .collect();
            let mut workers = Vec::new();
            for (kind, ranked) in self.ranked.iter().enumerate() {
                workers.extend(
                    ranked
                        .iter()
                        .filter(|&&(id, _)| !forbid.contains(&id) && !fixed_ids.contains(&id))
                        .take(seats)
                        .map(|&(_, gain)| (gain, kind != 0)),
                );
            }
            (workers.len() <= u32::BITS as usize).then_some(GoldPackingKey {
                room_base,
                left,
                workers,
            })
        }

        pub(super) fn packing_can_finish(&self, key: &GoldPackingKey) -> bool {
            self.packing_min_hunters(key).is_some()
        }

        fn packing_min_hunters(&self, key: &GoldPackingKey) -> Option<usize> {
            let GoldPackingKey {
                room_base,
                left,
                workers,
            } = key;
            let fixed_hunters = room_base.iter().map(|&(_, h)| h).sum::<usize>();
            let seats = left.iter().sum::<usize>();
            let teams: [Vec<Team>; 3] = left.map(|n| teams_with_capacity(workers, n));
            for total in fixed_hunters.max(self.min_hunters)
                ..=(fixed_hunters + seats).min(self.hunters.len())
            {
                let qualified: [Vec<(Team, i64)>; 3] = std::array::from_fn(|room| {
                    let (gain, hunters) = room_base[room];
                    teams[room]
                        .iter()
                        .copied()
                        .filter_map(|t| {
                            let room_hunters = (hunters + t.hunters) as i64;
                            let hunt = self
                                .hunt_per
                                .saturating_mul(total as i64)
                                .saturating_mul(room_hunters)
                                .min(self.hunt_cap);
                            let control = self.ordinary.max(self.hunt.saturating_add(hunt));
                            let fresh = self
                                .base
                                .saturating_add(control)
                                .saturating_add(gain)
                                .saturating_add(t.gain);
                            let rate = self
                                .historical_first_rates
                                .map_or(fresh, |old| old[room].max(fresh));
                            let needed = self
                                .production
                                .as_ref()
                                .map_or(self.first_rate, |p| p.min_rate[room]);
                            (rate >= needed).then_some((t, rate))
                        })
                        .collect()
                });
                let mut order = [0, 1, 2];
                order.sort_unstable_by_key(|&room| qualified[room].len());
                let [q0, q1, q2] = order.map(|room| qualified[room].as_slice());
                let need = total - fixed_hunters;
                let mut last: [Vec<(Team, i64)>; 4] = Default::default();
                for &(team, rate) in q2 {
                    last[team.hunters].push((team, rate));
                }
                for row in &mut last {
                    row.sort_unstable_by_key(|&(_, rate)| std::cmp::Reverse(rate));
                }
                for &(a, rate_a) in q0 {
                    for &(b, rate_b) in q1 {
                        let hunters = a.hunters + b.hunters;
                        if hunters > need || a.used & b.used != 0 {
                            continue;
                        }
                        let used = a.used | b.used;
                        let Some(row) = last.get(need - hunters) else {
                            continue;
                        };
                        // 其余两站和猎人数确定后，增加本站工时不会提高末班需求。
                        let Some(&(_, rate_c)) = row.iter().find(|&&(c, _)| used & c.used == 0)
                        else {
                            continue;
                        };
                        let mut rates = [0; 3];
                        [rates[order[0]], rates[order[1]], rates[order[2]]] =
                            [rate_a, rate_b, rate_c];
                        if self
                            .production
                            .as_ref()
                            .is_none_or(|need| need.possible(rates))
                        {
                            return Some(total);
                        }
                    }
                }
            }
            None
        }

        /// 按猎人人数分别选出最快的不同干员，忽略他们在其他岗位的职责。
        pub(super) fn factory_can_reach(
            &self,
            members: impl IntoIterator<Item = i64>,
            left: usize,
            available: impl Fn(i64) -> bool,
        ) -> bool {
            if left > 3
                || self
                    .historical_first_rates
                    .is_some_and(|old| old.iter().any(|&r| r >= self.first_rate))
            {
                return true;
            }
            let mut own = 0_i64;
            let mut hunters = 0;
            for id in members.into_iter().filter(|&id| id > 0) {
                let Some(&(rate, hunter)) = self.workers.get(&id) else {
                    return true;
                };
                own = own.saturating_add(rate);
                hunters += usize::from(hunter);
            }
            let mut best = [[0_i64; 4]; 2];
            let mut counts = [0_usize; 2];
            for (kind, ranked) in self.ranked.iter().enumerate() {
                for &(_, rate) in ranked.iter().filter(|&&(id, _)| available(id)).take(left) {
                    let n = counts[kind] + 1;
                    best[kind][n] = best[kind][n - 1].saturating_add(rate);
                    counts[kind] = n;
                }
            }
            for extra in 0..=counts[1].min(left) {
                let other = (left - extra).min(counts[0]);
                let gain = self
                    .hunt_per
                    .saturating_mul(self.hunters.len() as i64)
                    .saturating_mul((hunters + extra) as i64)
                    .min(self.hunt_cap);
                let room = self
                    .base
                    .saturating_add(self.ordinary.max(self.hunt.saturating_add(gain)))
                    .saturating_add(own)
                    .saturating_add(best[0][other])
                    .saturating_add(best[1][extra]);
                if room >= self.first_rate {
                    return true;
                }
            }
            false
        }
    }

    #[derive(Clone, Copy)]
    struct Team {
        used: u32,
        hunters: usize,
        gain: i64,
    }

    fn teams(workers: &[(i64, bool)]) -> Vec<Team> {
        teams_with_capacity(workers, 3)
    }

    fn teams_with_capacity(workers: &[(i64, bool)], seats: usize) -> Vec<Team> {
        fn expand(workers: &[(i64, bool)], i: usize, left: usize, team: Team, out: &mut Vec<Team>) {
            out.push(team);
            if left == 0 {
                return;
            }
            for j in i..workers.len() {
                let (rate, hunter) = workers[j];
                expand(
                    workers,
                    j + 1,
                    left - 1,
                    Team {
                        used: team.used | (1 << j),
                        hunters: team.hunters + usize::from(hunter),
                        gain: team.gain.saturating_add(rate),
                    },
                    out,
                );
            }
        }
        let mut out = Vec::new();
        expand(
            workers,
            0,
            seats,
            Team {
                used: 0,
                hunters: 0,
                gain: 0,
            },
            &mut out,
        );
        out
    }

    fn can_pack_three_disjoint_teams(teams: &[Team], hunters: Option<usize>) -> bool {
        for (i, a) in teams.iter().enumerate() {
            for (j, b) in teams.iter().enumerate().skip(i) {
                let used = a.used | b.used;
                let count = a.hunters + b.hunters;
                if a.used & b.used != 0 || hunters.is_some_and(|n| count > n) {
                    continue;
                }
                if teams[j..]
                    .iter()
                    .any(|c| c.used & used == 0 && hunters.is_none_or(|n| count + c.hunters == n))
                {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn necessary(
        bound: &rules::room_speed::GoldCrewBound,
        pool: &[i64],
        rate: i64,
    ) -> Option<GoldRequirement> {
        if rate <= bound.prior_peak || pool.binary_search(&bound.hunt_holder).is_err() {
            return None;
        }
        let rates: BTreeMap<_, _> = bound
            .workers
            .iter()
            .map(|&(id, value, hunter)| (id, (value, hunter)))
            .collect();
        let mut ordinary = Vec::new();
        let mut nonhunter = Vec::new();
        let mut hunters = Vec::new();
        let mut ids = BTreeSet::new();
        for &id in pool.iter().filter(|&&id| id > 0) {
            let &(value, hunter) = rates.get(&id)?;
            ordinary.push((value, false));
            if id == bound.hunt_holder {
                continue;
            }
            if hunter {
                ids.insert(id);
                hunters.push((value, true));
            } else {
                nonhunter.push((value, false));
            }
        }
        // 共九个岗位，每类保留前九名就能替代所有入选的同类低速干员。
        let clip = |w: &mut Vec<(i64, bool)>| {
            w.sort_unstable_by_key(|&(rate, _)| std::cmp::Reverse(rate));
            w.truncate(9);
        };
        clip(&mut ordinary);
        let base = bound.base.saturating_add(bound.ordinary_control);
        let ordinary: Vec<_> = teams(&ordinary)
            .into_iter()
            .filter(|t| base.saturating_add(t.gain) >= rate)
            .collect();
        if can_pack_three_disjoint_teams(&ordinary, None) {
            return None;
        }
        clip(&mut hunters);
        clip(&mut nonhunter);
        nonhunter.extend(hunters);
        let hunt_teams = teams(&nonhunter);
        let viable = (0..=ids.len().min(9)).find(|&count| {
            let qualifying: Vec<_> = hunt_teams
                .iter()
                .copied()
                .filter(|t| {
                    let local = bound
                        .hunt_per
                        .saturating_mul(count as i64)
                        .saturating_mul(t.hunters as i64)
                        .min(bound.hunt_cap);
                    let controller = bound
                        .ordinary_control
                        .max(bound.hunt_control.saturating_add(local));
                    bound.base.saturating_add(controller).saturating_add(t.gain) >= rate
                })
                .collect();
            can_pack_three_disjoint_teams(&qualifying, Some(count))
        })?;
        let mut ranked: [Vec<(i64, i64)>; 2] = [Vec::new(), Vec::new()];
        for &id in pool.iter().filter(|&&id| id > 0 && id != bound.hunt_holder) {
            let &(r, hunter) = rates.get(&id)?;
            ranked[usize::from(hunter)].push((id, r));
        }
        // 排除其他岗位的预留干员后，可能需要原排名九名以外的替补。
        for list in &mut ranked {
            list.sort_unstable_by_key(|&(id, value)| (std::cmp::Reverse(value), id));
        }
        Some(GoldRequirement {
            controller: bound.hunt_holder,
            hunters: ids,
            min_hunters: viable,
            first_rate: rate,
            first_premium: None,
            production: None,
            historical_first_rates: None,
            production_impossible: false,
            paid_trade_work: None,
            paid_trade_work_unavailable: None,
            first_trade_factory_footprints: None,
            station_roles: None,
            workers: rates,
            ranked,
            base: bound.base,
            ordinary: bound.ordinary_control,
            hunt: bound.hunt_control,
            hunt_per: bound.hunt_per,
            hunt_cap: bound.hunt_cap,
        })
    }

    /// As in necessary(), the caller's GoldCrewBound has excluded an initial
    /// hunt holder in control and hunters initially in factories. Canonical
    /// whole-room assignment then cannot create an unrecorded temporary hunt
    /// crew while the eventual ordinary-only block is taking effect.
    pub(super) fn necessary_from_joint_batches(
        bound: &rules::room_speed::GoldCrewBound,
        pool: &[i64],
        rate: i64,
        production: GoldBatchNeed,
        history: [i64; 3],
    ) -> Option<GoldRequirement> {
        if pool.binary_search(&bound.hunt_holder).is_err() || history.iter().any(|&h| h < 0) {
            return None;
        }
        let workers: BTreeMap<_, _> = bound
            .workers
            .iter()
            .map(|&(id, value, hunter)| (id, (value, hunter)))
            .collect();
        let mut ordinary = Vec::new();
        let mut hunters = BTreeSet::new();
        let mut ranked: [Vec<(i64, i64)>; 2] = Default::default();
        for &id in pool.iter().filter(|&&id| id > 0) {
            let &(gain, hunter) = workers.get(&id)?;
            if gain < 0 {
                return None;
            }
            ordinary.push((gain, false));
            if id != bound.hunt_holder {
                if hunter {
                    hunters.insert(id);
                }
                ranked[usize::from(hunter)].push((id, gain));
            }
        }
        ordinary.sort_unstable_by_key(|&(gain, _)| std::cmp::Reverse(gain));
        ordinary.truncate(9);
        let mut ordinary_teams = teams(&ordinary);
        ordinary_teams.sort_unstable_by_key(|team| std::cmp::Reverse(team.gain));
        let base = bound.base.saturating_add(bound.ordinary_control);
        let crew_rate = |room: usize, t: Team| history[room].max(base.saturating_add(t.gain));
        // With no hunt controller, still grant each station its full safe
        // retained rate. The ordinary profile lets *any* operator work. If
        // no three disjoint relaxed crews can meet the joint two-period batch
        // target, merely attaining the weaker individual floors is irrelevant.
        for &a in &ordinary_teams {
            let ra = crew_rate(0, a);
            if ra < production.min_rate[0] {
                continue;
            }
            for &b in &ordinary_teams {
                let rb = crew_rate(1, b);
                if rb < production.min_rate[1] || a.used & b.used != 0 {
                    continue;
                }
                let Some(c) = ordinary_teams
                    .iter()
                    .copied()
                    .find(|t| t.used & (a.used | b.used) == 0)
                else {
                    continue;
                };
                let rc = crew_rate(2, c);
                if rc >= production.min_rate[2] && production.possible([ra, rb, rc]) {
                    return None;
                }
            }
        }
        for list in &mut ranked {
            list.sort_unstable_by_key(|&(_, value)| std::cmp::Reverse(value));
        }
        let mut result = GoldRequirement {
            controller: bound.hunt_holder,
            hunters,
            min_hunters: 0,
            first_rate: rate,
            first_premium: None,
            production: Some(production),
            historical_first_rates: Some(history),
            production_impossible: false,
            paid_trade_work: None,
            paid_trade_work_unavailable: None,
            first_trade_factory_footprints: None,
            station_roles: None,
            workers,
            ranked,
            base: bound.base,
            ordinary: bound.ordinary_control,
            hunt: bound.hunt_control,
            hunt_per: bound.hunt_per,
            hunt_cap: bound.hunt_cap,
        };
        let empty: [Vec<i64>; 3] = Default::default();
        let key = result.packing_key(&empty)?;
        if let Some(minimum) = result.packing_min_hunters(&key) {
            result.min_hunters = minimum;
        } else {
            result.production_impossible = true;
        }
        Some(result)
    }
}

mod seed_seat {
    //! Bounded, non-proof neighborhood search on a replayed witness.
    //! Rebuild canonical last-period choices, never append extra assignments
    //! at the same time. The exact proof still traverses its full domain.
    use super::*;
    use anyhow::Context as _;

    pub(super) struct Refined {
        pub(super) node: Node,
        pub(super) evaluated: usize,
        pub(super) terminal_alternatives_evaluated: usize,
        pub(super) improved_seats: usize,
        pub(super) all_requested_seats_checked: bool,
    }

    /// A legal edit of the opening crew is replayed through *both* visits.
    /// Keep the best known terminal roster by absolute seat, rebuilding only
    /// the actual changes relative to each newly reached middle state.
    pub(super) fn first_seats(
        model: &mut Model<'_>,
        opening: &Node,
        mut best: Node,
        shifts: &[Shift],
        pool: &[i64],
        requested: &[String],
        deadline: Option<Instant>,
        guide: Option<&envelope::Envelope>,
    ) -> Result<Refined> {
        let [first, second] = *shifts else {
            anyhow::bail!("first-seat refinement requires exactly two visits");
        };
        ensure!(
            first.can_plan()
                && second.can_plan()
                && first.visit_at_end
                && second.visit_at_end
                && first.end == second.start
                && model.options.max_drones == 0
                && !model.options.drain_natural_drones
                && model.options.orundum.is_none()
                && (1..=8).contains(&requested.len()),
            "first-seat refinement requires two continuous planning visits and no drones or orundum"
        );
        let frame = Frame::new(model, opening.fork(), pool, first, false)?;
        let specs = requested
            .iter()
            .map(|spec| {
                let (slot, number) = spec
                    .strip_prefix("1/")
                    .context("expected 1/room:seat")?
                    .split_once(':')
                    .context("expected 1/room:seat")?;
                let pos = number
                    .parse::<usize>()?
                    .checked_sub(1)
                    .context("seat numbers start at one")?;
                let room = frame
                    .rooms
                    .iter()
                    .position(|r| r.id == slot && pos < r.current.len())
                    .context("invalid first-visit seat")?;
                Ok((room, pos))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut evaluated = 0;
        let mut terminal_alternatives_evaluated = 0;
        let mut improved_seats = 0;
        let mut all_requested_seats_checked = true;
        let slots = specs.len();
        for (number, (target, seat)) in specs.into_iter().enumerate() {
            let local_deadline = deadline.map(|end| {
                let now = Instant::now();
                now + end.saturating_duration_since(now) / (slots - number) as u32
            });
            if expired(deadline) {
                all_requested_seats_checked = false;
                break;
            }
            let path = best
                .witness
                .choices()
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            let [initial, terminal] = path.as_slice() else {
                anyhow::bail!("bad two-visit witness");
            };
            let old_middle = frame
                .evaluate(model, initial.clone(), first, 0)?
                .context("failed initial seed replay")?;
            let terminal_frame = Frame::new(model, old_middle, pool, second, true)?;
            let old_last = teams(&terminal_frame, terminal, pool);
            let old_teams = teams(&frame, initial, pool);
            let keep = old_teams[target][seat];
            let mut before = model.rank(&best, true);
            let mut improved = false;
            let mut priority = pool
                .iter()
                .copied()
                .filter(|&id| id != keep)
                .collect::<Vec<_>>();
            let target_room = &frame.rooms[target];
            if let Some(env) = guide {
                priority.sort_by_cached_key(|&id| {
                    let candidate = if target_room.manufacturing {
                        let rate = env
                            .work
                            .as_ref()
                            .and_then(|w| w.speed.opening_member_rates.get(&id))
                            .copied()
                            .flatten()
                            .unwrap_or_default();
                        (false, false, rate)
                    } else if target_room.control {
                        let gold = env
                            .work
                            .as_ref()
                            .is_some_and(|w| w.speed.control_gold.contains(&id));
                        let any = env
                            .work
                            .as_ref()
                            .is_some_and(|w| w.speed.control.contains(&id));
                        (gold, any, 0)
                    } else if target_room.production {
                        env.long_orders
                            .as_ref()
                            .map_or((false, false, 0), |long| long.incumbent_candidate_key(id))
                    } else {
                        (false, false, 0)
                    };
                    std::cmp::Reverse(candidate)
                });
            }
            for id in priority {
                if expired(local_deadline) {
                    all_requested_seats_checked = false;
                    break;
                }
                let mut desired = old_teams.clone();
                if id > 0 {
                    for room in &mut desired {
                        for member in room {
                            if *member == id {
                                *member = keep;
                            }
                        }
                    }
                }
                desired[target][seat] = id;
                let first_choice = for_teams(&frame, initial, &desired, pool);
                if !frame.accepts(&first_choice, pool, model.staff_limit(&frame.node)) {
                    continue;
                }
                evaluated += 1;
                let Some(middle) = frame.evaluate(model, first_choice, first, 0)? else {
                    continue;
                };
                let next = Frame::new(model, middle, pool, second, true)?;
                if next
                    .rooms
                    .iter()
                    .map(|r| (&r.id, r.current.len()))
                    .ne(terminal_frame
                        .rooms
                        .iter()
                        .map(|r| (&r.id, r.current.len())))
                {
                    continue;
                }
                let mut alternatives = vec![old_last.clone()];
                // The same seat on both sides of a visit can preserve real
                // warmup. Try that coordinated policy, not only a one-sided
                // change with the old end roster held rigidly fixed.
                let room = &frame.rooms[target].id;
                if let Some(last_target) = next
                    .rooms
                    .iter()
                    .position(|r| &r.id == room && seat < r.current.len())
                {
                    let replaced = old_last[last_target][seat];
                    if replaced != id {
                        let mut matched = old_last.clone();
                        if id > 0 {
                            for team in &mut matched {
                                for member in team {
                                    if *member == id {
                                        *member = replaced;
                                    }
                                }
                            }
                        }
                        matched[last_target][seat] = id;
                        alternatives.push(matched);
                    }
                }
                for desired_last in alternatives {
                    if expired(local_deadline) {
                        all_requested_seats_checked = false;
                        break;
                    }
                    let last_choice = for_teams(&next, terminal, &desired_last, pool);
                    if !next.accepts(&last_choice, pool, model.staff_limit(&next.node)) {
                        continue;
                    }
                    terminal_alternatives_evaluated += 1;
                    let Some(candidate) = next.evaluate(model, last_choice, second, 0)? else {
                        continue;
                    };
                    if model
                        .targets(&candidate)
                        .iter()
                        .any(|(_, goal, got)| got < goal)
                    {
                        continue;
                    }
                    let rank = model.rank(&candidate, true);
                    if rank > before {
                        before = rank;
                        best = candidate;
                        improved = true;
                    }
                }
            }
            improved_seats += usize::from(improved);
        }
        Ok(Refined {
            node: best,
            evaluated,
            terminal_alternatives_evaluated,
            improved_seats,
            all_requested_seats_checked,
        })
    }

    fn teams(frame: &Frame, template: &Choice, pool: &[i64]) -> Vec<Vec<i64>> {
        frame
            .rooms
            .iter()
            .map(|r| {
                template
                    .actions
                    .iter()
                    .find_map(|a| match a {
                        Action::Assign(slot, ids) if slot == &r.id => Some(ids.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| r.current.iter().map(|&id| pool[id]).collect())
            })
            .collect()
    }

    fn for_teams(frame: &Frame, template: &Choice, desired: &[Vec<i64>], pool: &[i64]) -> Choice {
        let mut changed = frame
            .rooms
            .iter()
            .zip(desired)
            .filter_map(|(room, team)| {
                (!room
                    .current
                    .iter()
                    .map(|&i| pool[i])
                    .eq(team.iter().copied()))
                .then(|| Action::Assign(room.id.clone(), team.clone()))
            })
            .collect::<Vec<_>>();
        changed.sort_unstable();
        let mut actions = template
            .actions
            .iter()
            .filter(|a| !matches!(a, Action::Assign(..)))
            .cloned()
            .collect::<Vec<_>>();
        actions.extend(changed);
        Choice {
            actions,
            orundum_active: template.orundum_active,
            delivery_floor: template.delivery_floor,
        }
    }

    pub(super) fn last_seats(
        model: &mut Model<'_>,
        opening: &Node,
        mut best: Node,
        shifts: &[Shift],
        pool: &[i64],
        requested: &[String],
        deadline: Option<Instant>,
    ) -> Result<Refined> {
        ensure!(
            !requested.is_empty() && requested.len() <= 8,
            "request one to eight witness seats"
        );
        ensure!(
            model.options.max_drones == 0
                && !model.options.drain_natural_drones
                && model.options.orundum.is_none(),
            "witness seat refinement requires no drones or orundum"
        );
        let path = best
            .witness
            .choices()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let (last, earlier) = shifts.split_last().context("missing witness periods")?;
        ensure!(
            last.can_plan() && last.visit_at_end && path.len() == shifts.len(),
            "terminal witness must have a planning visit"
        );
        let mut parent = opening.fork();
        let final_visit = shifts.iter().rposition(|shift| shift.visit_at_end);
        for (i, (&shift, choice)) in earlier.iter().zip(&path).enumerate() {
            if expired(deadline) {
                return Ok(Refined {
                    node: best,
                    evaluated: 0,
                    terminal_alternatives_evaluated: 0,
                    improved_seats: 0,
                    all_requested_seats_checked: false,
                });
            }
            let frame = Frame::new(model, parent, pool, shift, final_visit == Some(i))?;
            parent = frame
                .evaluate(model, choice.clone(), shift, 0)?
                .context("witness prefix failed before seat refinement")?;
        }
        let frame = Frame::new(model, parent, pool, *last, true)?;
        let staff_limit = model.staff_limit(&frame.node);
        let specs = requested
            .iter()
            .map(|spec| {
                let (slot, number) = spec.split_once(':').context("expected room:seat")?;
                let seat = number
                    .parse::<usize>()?
                    .checked_sub(1)
                    .context("seat numbers start at one")?;
                let room = frame
                    .rooms
                    .iter()
                    .position(|r| r.id == slot && seat < r.current.len())
                    .with_context(|| format!("unavailable terminal witness seat {spec}"))?;
                Ok((room, seat))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut evaluated = 0;
        let mut terminal_alternatives_evaluated = 0;
        let mut improved_seats = 0;
        let mut all_requested_seats_checked = true;
        'requested: for (target, seat) in specs {
            let last_choice = best
                .witness
                .choices()
                .last()
                .copied()
                .context("missing last witness")?
                .clone();
            let prefix: Vec<_> = last_choice
                .actions
                .iter()
                .filter(|a| !matches!(a, Action::Assign(..)))
                .cloned()
                .collect();
            let desired = frame
                .rooms
                .iter()
                .map(|r| {
                    last_choice
                        .actions
                        .iter()
                        .find_map(|a| match a {
                            Action::Assign(slot, ids) if slot == &r.id => Some(ids.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| r.current.iter().map(|&id| pool[id]).collect())
                })
                .collect::<Vec<_>>();
            let mut locations = BTreeMap::new();
            for (room, team) in desired.iter().enumerate() {
                for (position, &id) in team.iter().enumerate() {
                    if id > 0 {
                        ensure!(
                            locations.insert(id, (room, position)).is_none(),
                            "duplicate staff in witness"
                        );
                    }
                }
            }
            let old = desired[target][seat];
            let mut before_rank = model.rank(&best, true);
            let mut improved = false;
            for &id in pool.iter().filter(|&&id| id != old) {
                if expired(deadline) {
                    improved_seats += usize::from(improved);
                    all_requested_seats_checked = false;
                    break 'requested;
                }
                let mut teams = desired.clone();
                if let Some(&(room, position)) = locations.get(&id) {
                    teams[room][position] = old;
                }
                teams[target][seat] = id;
                let mut assignment = frame
                    .rooms
                    .iter()
                    .zip(teams)
                    .filter_map(|(room, team)| {
                        (!room
                            .current
                            .iter()
                            .map(|&i| pool[i])
                            .eq(team.iter().copied()))
                        .then(|| Action::Assign(room.id.clone(), team))
                    })
                    .collect::<Vec<_>>();
                assignment.sort_unstable();
                let mut actions = prefix.clone();
                actions.extend(assignment);
                let choice = Choice {
                    actions,
                    orundum_active: last_choice.orundum_active,
                    delivery_floor: last_choice.delivery_floor,
                };
                if !frame.accepts(&choice, pool, staff_limit) {
                    continue;
                }
                evaluated += 1;
                terminal_alternatives_evaluated += 1;
                let Some(candidate) = frame.evaluate(model, choice, *last, 0)? else {
                    continue;
                };
                if model
                    .targets(&candidate)
                    .iter()
                    .any(|(_, goal, got)| got < goal)
                {
                    continue;
                }
                let rank = model.rank(&candidate, true);
                if rank > before_rank {
                    before_rank = rank;
                    best = candidate;
                    improved = true;
                }
            }
            improved_seats += usize::from(improved);
        }
        Ok(Refined {
            node: best,
            evaluated,
            terminal_alternatives_evaluated,
            improved_seats,
            all_requested_seats_checked,
        })
    }
}

mod trade_opening {
    use super::*;

    /// Compare the exact old order sources before and after opening actions,
    /// without using the pre-assignment rate or retaining a pre-frame catalog.
    pub(super) struct TradeOpening {
        before: BTreeMap<String, Value>,
        holder: i64,
        need: i64,
        start: i64,
        seconds: i64,
    }

    fn sources(state: &mut PlayerState, start: i64) -> Option<BTreeMap<String, Value>> {
        if rules::accrue::building_clock(state) != Some(start) {
            return None;
        }
        let slots = state.object_keys(&["building", "rooms", "TRADING"])?;
        let mut rows = BTreeMap::new();
        for slot in slots {
            let room = state.get(&["building", "rooms", "TRADING", &slot])?;
            let last = room["lastUpdateTime"].as_i64()?;
            if room["strategy"].as_str() != Some("O_GOLD") || last < start {
                return None;
            }
            let next = &room["next"];
            let id = next["order"].as_i64()?;
            let max = next["maxPoint"].as_i64()?;
            let remaining = next["processPoint"].as_f64()?;
            if remaining <= 0.0 || !remaining.is_finite() || remaining >= max as f64 {
                return None;
            }
            let stock = room["stock"].as_array()?;
            let pending =
                dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", &slot]);
            if pending.as_ref().is_some_and(|o| {
                o["instId"].as_i64() != Some(id) || o["type"].as_str() != Some("O_GOLD")
            }) {
                return None;
            }
            rows.insert(slot, json!([last, id, max, remaining, stock, pending]));
        }
        (!rows.is_empty()).then_some(rows)
    }

    impl TradeOpening {
        pub(super) fn capture(
            state: &mut PlayerState,
            holder: i64,
            need: i64,
            shift: Shift,
        ) -> Option<Self> {
            if holder <= 0 || need <= 0 || !shift.can_plan() || !shift.visit_at_end {
                return None;
            }
            let seconds = shift.end.checked_sub(shift.start)?;
            if seconds <= 0 {
                return None;
            }
            Some(Self {
                before: sources(state, shift.start)?,
                holder,
                need,
                start: shift.start,
                seconds,
            })
        }

        pub(super) fn excludes(
            &self,
            bound: &rules::trading::LongOrderBound,
            state: &mut PlayerState,
        ) -> bool {
            if bound.holder != self.holder
                || sources(state, self.start).as_ref() != Some(&self.before)
            {
                return false;
            }
            let mut stations = self.before.keys().filter_map(|id| {
                let final_crew = room_ids(state, id);
                final_crew
                    .contains(&self.holder)
                    .then_some((id, final_crew))
            });
            let Some((slot, crew)) = stations.next() else {
                return false;
            };
            if stations.next().is_some() {
                return false;
            }
            drop(stations);
            let Some(saved) =
                state.get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"])
            else {
                return false;
            };
            let Some(clock) =
                bound.crew_order_clock_for_fixed_current_staff(state, self.start, self.seconds)
            else {
                return false;
            };
            // Every projection from here on either keeps this actual stored
            // rate or uses this final crew; the replaced crew earns no time.
            bound
                .crew_orders_at_most(&clock, state, slot, &crew, &crew, saved)
                .is_some_and(|n| n < self.need)
        }
    }
}
