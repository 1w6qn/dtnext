use super::factory::{factory_is_current, retained_factory_rate};
use super::*;

impl Work {
    /// 仅在班初时钟重放配方前缀，不额外收货。
    pub(in super::super) fn history_after_recipe_prefix(
        &self, model: &Model<'_>, state: &mut PlayerState, start: i64, mask: usize,
    ) -> Option<Vec<i64>> {
        if rules::accrue::building_clock(state) != Some(start)
            || model.options.uses_drones_or_orundum()
            || model.rooms.iter().filter(|r| r.kind == "TRADING").any(|r|
                state.get_str(&["building", "rooms", "TRADING", &r.id, "strategy"]).as_deref() != Some("O_GOLD"))
        { return None; }
        let support = self.speed.mixed_supports.first()?;
        let mut staged = state.fork();
        let mut prefix = Vec::new();
        let mut wanted = BTreeMap::new();
        // 配方先于排班，房间顺序须与 Frame::with_order 一致。
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if !room.production.enabled || room.production.mandatory.is_some() { return None; }
            let index = self.factory_index(&room.id)?;
            let gold = mask & (1 << index) != 0;
            if staged.get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "state"]) != Some(1)
                || !factory_is_current(&mut staged, &room.id, start) {
                return None;
            }
            let current = current_formula(&mut staged, &room.id)?;
            let mut candidates = std::iter::once(&current).chain(room.production.options.iter())
                .filter(|f| self.observed_recipe_types.get(f.as_str()) == Some(&gold))
                .collect::<BTreeSet<_>>();
            if candidates.len() != 1 { return None; }
            let chosen = candidates.pop_first()?.as_str().to_owned();
            if chosen != current { prefix.push(Action::Formula(room.id.clone(), chosen.clone(), None)); }
            wanted.insert(room.id.clone(), (chosen, gold));
        }
        if wanted.len() != self.stations.len() { return None; }
        // 换方可能将未来的房间时钟重置到班初，但不能提前获得工时。
        let (applied, moves) = model.apply_actions(&mut staged, &prefix, start).ok()??;
        // 分开执行前缀与排班依赖 apply_actions 不推进时钟或额外结算。
        if moves != 0 || applied.len() != prefix.len()
            || rules::accrue::building_clock(&mut staged) != Some(start) { return None; }
        self.stations.iter().map(|station| {
            let (chosen, gold) = wanted.get(&station.id)?;
            let slot = &station.id;
            if current_formula(&mut staged, slot).as_ref() != Some(chosen)
                || !factory_is_current(&mut staged, slot, start) {
                return None;
            }
            let raw = retained_factory_rate(&mut staged, slot)?;
            let initial = room_ids(state, slot);
            let at_prefix = room_ids(&mut staged, slot);
            if at_prefix != initial { return None; }
            // 本站换人前只可能减员。后续刷新失败会保留旧值，因此旧速度和重算上界都要覆盖。
            support.product_roster_peak(*gold, &at_prefix).map(|fresh| fresh.max(raw))
        }).collect()
    }

    pub(in super::super) fn opening_mask(&self, model: &Model<'_>, state: &mut PlayerState, actions: &[Action]) -> Option<usize> {
        self.stations.iter().enumerate().try_fold(0, |mask, (i, station)| {
            let override_id = actions.iter().rev().find_map(|action| match action {
                Action::Formula(slot, id, _) if slot == &station.id => Some(id.as_str()),
                _ => None,
            });
            let mandatory = model.rooms.iter().find(|room| room.id == station.id)?.production.mandatory.as_deref();
            let stored;
            let recipe = match override_id.or(mandatory) {
                Some(id) => id,
                None => {
                    stored = current_formula(state, &station.id)?;
                    stored.as_str()
                }
            };
            let item = &model.formulas.get(recipe)?.item_id;
            if item == GOLD_BAR { Some(mask | (1 << i)) }
            else if model.exp_items.contains_key(item) { Some(mask) }
            else { None }
        })
    }

    pub(in super::super) fn output(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
        seconds: i64,
        opening_actions: Option<OpeningConstraint<'_>>,
        hard_target: Option<ProductionTarget>,
        comparison: Option<candidates::Rank>,
        value: impl Fn(i64, i64, PairLane) -> Option<candidates::Rank>,
    ) -> Option<Output> {
        let start = shifts[0].start;
        let mut shared = self.speed.total_rate.checked_mul(seconds)?;
        let single = self.speed.single_rate.checked_mul(seconds)?;
        let mut bars = 0;
        let mut records = 0;
        let mut gold_credit = 0_i64;
        let mut exp_credit = 0_i64;
        let mut openings = Vec::with_capacity(self.stations.len());
        for station in &self.stations {
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            let last = state.get_i64(&path("lastUpdateTime")).unwrap_or(start);
            let lag = start.checked_sub(last)?.max(0);
            let progress = state
                .get_f64(&path("processPoint"))
                .unwrap_or_default()
                .max(0.0);
            let progress = (progress * SCALE as f64).ceil() as i64;
            // 每次有效结算至少推进一秒。将每秒的浮点吸附误差放宽到万分之一点。
            let overhead = lag
                .checked_mul(self.speed.single_rate)?
                .checked_add(seconds)?
                .checked_add(lag)?;
            let credit = overhead.checked_add(progress)?;
            let current = current_formula(state, &station.id);
            let item = current
                .as_ref()
                .and_then(|id| model.formulas.get(id))
                .map(|f| &f.item_id);
            let gold = item.is_some_and(|id| id == GOLD_BAR);
            let experience = item.is_some_and(|id| model.exp_items.contains_key(id));
            openings.push(StationOpening { station, lag, progress, gold, experience });
            // 总工时上界允许未知配方带入进度，逐站换方只延续已知产物。
            let allowance = |same| if item.is_none() || same { credit } else { overhead };
            gold_credit = gold_credit.checked_add(allowance(gold))?;
            exp_credit = exp_credit.checked_add(allowance(experience))?;
            let local = single.checked_add(credit)?;
            if local > 1_000_000_000 * SCALE {
                return None;
            }
            shared = shared.checked_add(credit)?;
            let points = local / SCALE;
            if station.gold {
                bars += points / self.gold.points;
            }
            if station.experience {
                records += points / self.experience.points;
            }
        }
        let points = shared / SCALE;
        let mut bars = bars.min(points / self.gold.points);
        let mut records = records.min(points / self.experience.points);
        let gold_work = self.gold_work(shifts);
        let experience_work = |n: i64| {
            n.checked_mul(self.experience.points)?
                .checked_mul(SCALE)
                .map(|work| work.saturating_sub(exp_credit).max(0))
        };
        let simultaneous = |n: i64| -> Option<i64> {
            let (unit, available) = gold_work.as_ref()?;
            let need = experience_work(n)?;
            let step = unit.checked_mul(self.speed.single_rate)?;
            let occupied = need / step + i64::from(need % step != 0);
            let work = available
                .get(usize::try_from(occupied).ok()?)
                .copied()
                .unwrap_or(0);
            Some(work.checked_add(gold_credit)? / SCALE / self.gold.points)
        };
        bars = bars.min(simultaneous(0).unwrap_or(bars));
        let products = self
            .product_work_suffixes
            .len()
            .checked_sub(shifts.len())
            .and_then(|index| self.product_work_suffixes.get(index))
            .and_then(Option::as_ref);
        let product_bars = |n: i64| -> Option<i64> {
            let pairs = products.as_ref()?;
            let needed = experience_work(n)?;
            pairs
                .get(pairs.partition_point(|&(_, xp)| xp < needed))
                .map(|&(gold, _)| gold.saturating_add(gold_credit) / SCALE / self.gold.points)
        };
        if let Some(pairs) = &products {
            let &(_, peak_exp) = pairs.last()?;
            records =
                records.min(peak_exp.checked_add(exp_credit)? / SCALE / self.experience.points);
            bars = bars.min(product_bars(0)?);
        }
        let frontier = self.station_frontier(&openings, shifts);
        if let Some(limits) = &frontier {
            bars = bars.min(limits[0]);
            records = records.min(limits.len() as i64 - 1);
        }
        // 固定经验批数后，剩余生产点全部用于赤金即为该切片的上界。
        if records > 10_000 {
            return None;
        }
        let rank = (0..=records)
            .filter_map(|n| {
                let local = frontier.as_ref().map_or(bars, |limits| limits[n as usize]);
                let local = local.min(simultaneous(n).unwrap_or(local));
                let local = local.min(product_bars(n).unwrap_or(local));
                let gold = local.min((points - n * self.experience.points) / self.gold.points);
                value(gold * self.gold.output, n * self.experience.output, PairLane::Work)
            })
            .max();
        let recipe_cases = self.recipe_cases(model, state, shifts, points, opening_actions, hard_target, comparison, &value);
        let rank = if let Some(cases) = &recipe_cases {
            rank.zip(cases.ranks.iter().flatten().max().copied()).map(|(a, b)| a.min(b))
        } else { rank };
        Some(Output {
            recipe_cases,
            bars: bars * self.gold.output,
            exp: records * self.experience.output,
            rank,
            product_frontier_size: products.map(Vec::len),
            station_frontier: frontier.is_some(),
        })
    }
}
