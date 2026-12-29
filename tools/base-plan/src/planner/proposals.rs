use super::*;

const LOW_MOOD: f64 = rules::FULL_AP as f64 / 3.0;

impl Model<'_> {
    pub(super) fn actions(&self, state: &mut PlayerState, limit: usize) -> Vec<Vec<Action>> {
        let seats: Vec<_> = self.rooms.iter().map(|r| room_ids(state, &r.id)).collect();
        let occupied: BTreeMap<_, _> = seats
            .iter()
            .enumerate()
            .flat_map(|(room, ids)| {
                ids.iter()
                    .enumerate()
                    .filter(|(_, id)| **id > 0)
                    .map(move |(seat, id)| (*id, (room, seat)))
            })
            .collect();
        let mut proposals = vec![vec![]];
        let strategies: Vec<_> = self
            .rooms
            .iter()
            .filter(|r| r.kind == "TRADING" && !self.options.daily.fixed_trades.contains(&r.id))
            .filter(|r| {
                self.options
                    .orundum
                    .as_ref()
                    .is_none_or(|o| o.trade_slot != r.id)
            })
            .filter(|r| {
                state
                    .get_str(&["building", "rooms", "TRADING", &r.id, "strategy"])
                    .is_some_and(|strategy| strategy != "O_GOLD")
            })
            .map(|r| Action::TradeGold(r.id.clone()))
            .collect();
        if !strategies.is_empty() {
            proposals.push(strategies.clone());
        }
        let mut room_candidates = vec![Vec::new(); self.rooms.len()];
        let mut preferred = Vec::new();
        let mut recipe_choices = Vec::new();
        let mut refreshed_all = Vec::new();
        let mut taken = BTreeSet::new();
        for (index, r) in self.rooms.iter().enumerate() {
            if r.kind == "MANUFACTURE" && r.production.mandatory.is_none() {
                let current = current_formula(state, &r.id);
                let active =
                    state.get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"]) == Some(1);
                if r.production.enabled && r.production.options.len() >= 2 {
                    let choices: Vec<_> = r
                        .production
                        .options
                        .iter()
                        .map(|recipe| {
                            (!active || current.as_ref() != Some(recipe))
                                .then(|| Action::Formula(r.id.clone(), recipe.clone(), None))
                        })
                        .collect();
                    recipe_choices.push(choices);
                }
                for (choice, recipe) in r.production.options.iter().enumerate() {
                    if active && current.as_ref() == Some(recipe)
                        || !r.production.enabled
                            && choice > 0
                            && (!active || current.as_ref() != r.production.options.first())
                    {
                        continue;
                    }
                    let action = Action::Formula(r.id.clone(), recipe.clone(), None);
                    if choice == 0 {
                        preferred.push(action.clone());
                    }
                    room_candidates[index].push(vec![action]);
                }
            }
            if !r.auto_assignment
                || self.options.max_staff_rooms_per_shift == Some(0)
                || self.options.max_total_staff_room_changes == Some(0)
            {
                continue;
            }
            if seats[index].len() > r.seats {
                // 不把旧档的异常超编当成可应用的换班方案。
                continue;
            }
            let mut team = seats[index].clone();
            team.resize(r.seats, -1);
            let mut ranked: Vec<_> = self
                .shortlist
                .get(r.kind.as_str())
                .into_iter()
                .flatten()
                .map(|&(id, skill_count)| {
                    let ap = state
                        .get_f64(&["building", "chars", &id.to_string(), "ap"])
                        .unwrap_or(0.0);
                    let priority = if r.kind == "DORMITORY" {
                        (ap < rules::FULL_AP as f64, skill_count, -(ap as i64))
                    } else {
                        (ap > 0.0, skill_count, ap as i64)
                    };
                    (std::cmp::Reverse(priority), id)
                })
                .collect();
            ranked.sort_unstable();
            let mut fresh = team.clone();
            let mut free = ranked
                .iter()
                .map(|&(_, id)| id)
                .filter(|id| !occupied.contains_key(id));
            if r.kind != "DORMITORY" {
                for place in &mut fresh {
                    if self.options.daily.locked_staff.contains(place) {
                        continue;
                    }
                    let low_mood = *place < 0
                        || state
                            .get_f64(&["building", "chars", &place.to_string(), "ap"])
                            .unwrap_or(0.0)
                            < LOW_MOOD;
                    if low_mood {
                        if let Some(id) = free.find(|id| !taken.contains(id)) {
                            *place = id;
                        }
                    }
                }
                if fresh != team {
                    let assigned = Action::Assign(r.id.clone(), fresh.clone());
                    room_candidates[index].push(vec![assigned.clone()]);
                    if self
                        .options
                        .max_staff_rooms_per_shift
                        .is_none_or(|cap| refreshed_all.len() < cap)
                    {
                        refreshed_all.push(assigned);
                        taken.extend(fresh.into_iter().filter(|id| *id > 0));
                    }
                }
            }
            let mut positions: Vec<_> = (0..team.len())
                .filter(|&pos| !self.options.daily.locked_staff.contains(&team[pos]))
                .collect();
            positions.sort_by_key(|&pos| {
                let id = team[pos];
                (
                    id > 0,
                    state
                        .get_f64(&["building", "chars", &id.to_string(), "ap"])
                        .unwrap_or(0.0) as i64,
                    pos,
                )
            });
            for &(_, id) in ranked.iter().take(12) {
                if team.contains(&id) {
                    continue;
                }
                for &pos in positions.iter().take(2) {
                    let old = team[pos];
                    let mut updated = team.clone();
                    updated[pos] = id;
                    let mut actions = vec![Action::Assign(r.id.clone(), updated)];
                    if let Some(&(source, seat)) = occupied.get(&id) {
                        let other = &self.rooms[source];
                        if !other.auto_assignment
                            || seats[source].len() > other.seats
                            || self.options.max_staff_rooms_per_shift == Some(1)
                        {
                            continue;
                        }
                        let mut other_ids = seats[source].clone();
                        other_ids[seat] = old;
                        actions.push(Action::Assign(other.id.clone(), other_ids));
                    }
                    room_candidates[index].push(actions);
                }
            }
            if r.kind == "TRADING"
                && team.len() >= 2
                && team[0] > 0
                && team[1] > 0
                && !team[..2]
                    .iter()
                    .any(|id| self.options.daily.locked_staff.contains(id))
            {
                team.swap(0, 1);
                room_candidates[index].push(vec![Action::Assign(r.id.clone(), team)]);
            }
        }
        if !preferred.is_empty() {
            proposals.push(preferred.clone());
        }
        let alternate: Vec<_> = recipe_choices
            .iter()
            .filter_map(|pair| pair[1].clone())
            .collect();
        if !alternate.is_empty() {
            proposals.push(alternate.clone());
        }
        if !strategies.is_empty() && !preferred.is_empty() {
            proposals.push(strategies.iter().chain(&preferred).cloned().collect());
        }
        if !refreshed_all.is_empty() {
            proposals.push(refreshed_all.clone());
            if !alternate.is_empty() {
                proposals.push(
                    alternate
                        .into_iter()
                        .chain(refreshed_all.iter().cloned())
                        .collect(),
                );
            }
            if !preferred.is_empty() || !strategies.is_empty() {
                proposals.push(
                    strategies
                        .into_iter()
                        .chain(preferred)
                        .chain(refreshed_all)
                        .collect(),
                );
            }
        }
        let mut seen = BTreeSet::new();
        proposals.retain(|plan| seen.insert(plan.clone()));
        let available = limit.saturating_sub(proposals.len());
        let reserve_staff_candidates = self.rooms.iter().any(|r| r.auto_assignment)
            && self.options.max_staff_rooms_per_shift != Some(0);
        let recipe_budget = if reserve_staff_candidates {
            available.div_ceil(2)
        } else {
            available
        };
        for plan in sample_recipe_combinations(&recipe_choices, recipe_budget) {
            if seen.insert(plan.clone()) {
                proposals.push(plan);
            }
        }
        // 先给生产房留换人机会，避免宿舍和重复配方耗尽预算。
        for (room, choices) in self.rooms.iter().zip(&room_candidates) {
            if proposals.len() >= limit {
                break;
            }
            if matches!(room.kind.as_str(), "MANUFACTURE" | "TRADING") {
                if let Some(team) = choices.iter().find(|plan| {
                    matches!(plan.first(), Some(Action::Assign(..))) && !seen.contains(*plan)
                }) {
                    seen.insert(team.clone());
                    proposals.push(team.clone());
                }
            }
        }
        for rank in 0..room_candidates
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or_default()
        {
            for options in &room_candidates {
                if proposals.len() >= limit {
                    proposals.truncate(limit);
                    return proposals;
                }
                if let Some(option) = options.get(rank) {
                    if seen.insert(option.clone()) {
                        proposals.push(option.clone());
                    }
                }
            }
        }
        for (index, choices) in room_candidates.iter().enumerate() {
            if proposals.len() >= limit {
                break;
            }
            add_team_variants(&self.rooms[index], &seats[index], choices, |plan| {
                if seen.insert(plan.clone()) {
                    proposals.push(plan);
                }
                proposals.len() < limit
            });
        }
        proposals.truncate(limit);
        proposals
    }
}

fn add_team_variants(
    room: &Room,
    seats: &[i64],
    choices: &[Vec<Action>],
    mut offer: impl FnMut(Vec<Action>) -> bool,
) {
    // 只组合单房操作，跨房交换必须保留原来的成对动作。
    let mut teams = Vec::new();
    let mut replacements = BTreeSet::new();
    let mut recipes = vec![None];
    for plan in choices {
        match plan.as_slice() {
            [Action::Assign(_, team)] => {
                teams.push(team);
                for (pos, &id) in team.iter().enumerate() {
                    if id > 0 && seats.get(pos) != Some(&id) {
                        replacements.insert((pos, id));
                    }
                }
            }
            [recipe @ Action::Formula(..)] => recipes.push(Some(recipe)),
            _ => {}
        }
    }
    for base in teams {
        for &(pos, id) in &replacements {
            if base.contains(&id) {
                continue;
            }
            let mut team = base.clone();
            team[pos] = id;
            let assign = Action::Assign(room.id.clone(), team);
            for &recipe in &recipes {
                let mut plan = Vec::new();
                plan.extend(recipe.cloned());
                plan.push(assign.clone());
                if !offer(plan) {
                    return;
                }
            }
        }
    }
}

fn sample_recipe_combinations(choices: &[Vec<Option<Action>>], budget: usize) -> Vec<Vec<Action>> {
    let n = choices.len();
    if n < 2 || budget == 0 {
        return Vec::new();
    }
    let plan = |select: &dyn Fn(usize) -> usize| {
        choices
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row[select(i)].clone())
            .collect()
    };
    if choices.iter().all(|row| row.len() == 2) {
        if let Some(count) = 1usize
            .checked_shl(n as u32)
            .filter(|count| *count - 2 <= budget)
        {
            return (1..count - 1)
                .map(|mask| plan(&|i| (mask >> i) & 1))
                .collect();
        }
        return (0..budget.min(n.saturating_mul(n - 1)))
            .map(|k| {
                let offset = k / (n - 1);
                let split = 1 + k % (n - 1);
                plan(&|i| usize::from((i + offset) % n < split))
            })
            .collect();
    }
    let width = choices
        .iter()
        .try_fold(1_usize, |total, row| total.checked_mul(row.len()));
    if let Some(width) = width.filter(|&w| w <= budget) {
        let mut stride = 1;
        let strides: Vec<_> = choices
            .iter()
            .map(|row| {
                let previous = stride;
                stride *= row.len();
                previous
            })
            .collect();
        (0..width)
            .map(|k| plan(&|i| (k / strides[i]) % choices[i].len()))
            .collect()
    } else {
        (0..budget)
            .map(|k| plan(&|i| ((i + k % n) % n + k / n) % choices[i].len()))
            .collect()
    }
}
