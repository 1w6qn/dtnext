use super::*;

impl Frame {
    pub(super) fn witness_meets_gold_roles(
        &self,
        choice: &Choice,
        pool: &[i64],
        gold: &gold_requirement::GoldRequirement,
    ) -> bool {
        let mut controller = false;
        let mut hunters = 0;
        let mut premium_found = gold.first_premium.is_none();
        for room in &self.rooms {
            let chosen = choice
                .actions
                .iter()
                .find_map(|action| match action {
                    Action::Assign(slot, ids) if slot == &room.id => Some(ids.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| room.current.iter().map(|&i| pool[i]).collect());
            controller |= room.control && chosen.contains(&gold.controller);
            premium_found |= gold
                .first_premium
                .as_ref()
                .is_some_and(|req| req.stations.contains(&room.id) && chosen.contains(&req.holder));
            if room.manufacturing {
                if !gold.factory_can_reach(chosen.iter().copied(), 0, |_| false) {
                    return false;
                }
                hunters += chosen
                    .iter()
                    .filter(|id| gold.hunters.contains(*id))
                    .count();
            }
        }
        controller && hunters >= gold.min_hunters && premium_found
    }

    /// Upper bound uniform on a raw cell's feasible recipe prefixes. Keep
    /// canonical raw axes (including aliases) and fail open on unknown masks.
    pub(super) fn scoped_recipe_ceiling(
        &mut self,
        scope: &RootCell,
        model: &Model<'_>,
        work: &work::Work,
        ranks: &[Option<candidates::Rank>],
    ) -> Option<Option<candidates::Rank>> {
        if !self.choices_first {
            return None;
        }
        let mut ranges = Vec::new();
        let mut count = 1_usize;
        for (i, _) in self.choices.iter().enumerate() {
            let (lo, hi) = if let Some(&digit) = scope.prefix.get(i) {
                (digit, digit.checked_add(1)?)
            } else if i == scope.prefix.len() {
                scope.next_digit.map_or((0, self.radix[i]), |[a, b]| (a, b))
            } else {
                (0, self.radix[i])
            };
            if hi > self.radix[i] || lo >= hi {
                return None;
            }
            count = count.checked_mul(hi - lo)?;
            if count > 256 {
                return None;
            }
            ranges.push((lo, hi));
        }
        let mut digits: Vec<_> = ranges.iter().map(|&(lo, _)| lo).collect();
        let mut best = None;
        for _ in 0..count {
            let actions = self
                .choices
                .iter()
                .zip(&digits)
                .filter_map(|(row, digit)| {
                    digit
                        .checked_sub(1)
                        .and_then(|index| row.get(index))
                        .cloned()
                })
                .collect::<Vec<_>>();
            let mask = work.opening_mask(model, &mut self.node.state, &actions)?;
            best = best.max(*ranks.get(mask)?);
            for (index, digit) in digits.iter_mut().enumerate().rev() {
                *digit += 1;
                if *digit < ranges[index].1 {
                    break;
                }
                *digit = ranges[index].0;
            }
        }
        Some(best)
    }

    pub(super) fn current_recipe_mask(&mut self, model: &Model<'_>, work: &work::Work) -> Option<usize> {
        if !self.choices_first {
            return None;
        }
        let digits = &self.digits[..self.choices.len()];
        if self
            .recipe_mask_key
            .as_ref()
            .is_none_or(|(key, _)| key != digits)
        {
            let actions = self
                .choices
                .iter()
                .zip(digits)
                .filter_map(|(row, digit)| {
                    digit
                        .checked_sub(1)
                        .and_then(|index| row.get(index))
                        .cloned()
                })
                .collect::<Vec<_>>();
            let mask = work.opening_mask(model, &mut self.node.state, &actions);
            self.recipe_mask_key = Some((digits.to_vec(), mask));
        }
        self.recipe_mask_key.as_ref().and_then(|(_, mask)| *mask)
    }

    pub(super) fn premium_crew(&self) -> Option<(i64, i64)> {
        self.final_premium
            .as_ref()
            .map(|&(holder, need, _)| (holder, need))
            .or_else(|| {
                self.opening_gold
                    .as_ref()
                    .and_then(|r| r.first_premium.as_ref())
                    .map(|p| (p.holder, p.first_new_required))
            })
    }
}
