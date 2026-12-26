use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

use anyhow::Result;
use dtnext_rules_base as rules;
use dtnext_state::PlayerState;
use serde_json::json;

use super::super::room_ids;
use super::{
    push_unique, room_speed, skilled_operators, with_opening, Action, Candidates, Line, Model,
};

struct OpeningTeams {
    teams: BTreeMap<String, Vec<i64>>,
    occupied: BTreeMap<i64, (String, usize)>,
}

impl OpeningTeams {
    fn load(model: &Model<'_>, sample: &mut PlayerState) -> Self {
        let mut occupied = BTreeMap::new();
        let mut teams = BTreeMap::new();
        for room in model.rooms.iter().filter(|r| r.auto_assignment) {
            let mut team = room_ids(sample, &room.id);
            team.resize(room.seats, -1);
            for (i, &id) in team.iter().enumerate().filter(|(_, id)| **id > 0) {
                occupied.insert(id, (room.id.clone(), i));
            }
            teams.insert(room.id.clone(), team);
        }
        Self { teams, occupied }
    }

    fn actions(&self, room: &str, pos: usize, id: i64) -> Vec<Action> {
        let mut team = self.teams[room].clone();
        let old = std::mem::replace(&mut team[pos], id);
        let mut actions = vec![Action::Assign(room.to_owned(), team)];
        if let Some((source, seat)) = self.occupied.get(&id) {
            let mut other = self.teams[source].clone();
            other[*seat] = old;
            actions.push(Action::Assign(source.clone(), other));
        }
        actions
    }

    fn combine(&self, swaps: &[Swap], candidates: &mut Candidates, gain: impl Fn(&Swap) -> i64) {
        let mut joint = self.teams.clone();
        let mut seen = BTreeSet::new();
        for swap in swaps {
            if gain(swap) <= 0 {
                break;
            }
            let old = self.teams[&swap.room][swap.pos];
            if seen.contains(&swap.id) || seen.contains(&old) || joint[&swap.room][swap.pos] != old
            {
                continue;
            }
            if let Some((src, seat)) = self.occupied.get(&swap.id) {
                joint.get_mut(src).unwrap()[*seat] = old;
            }
            joint.get_mut(&swap.room).unwrap()[swap.pos] = swap.id;
            seen.insert(swap.id);
            if old > 0 {
                seen.insert(old);
            }
            let mut line = candidates.base.clone();
            line[0].extend(
                joint
                    .iter()
                    .filter(|(room, team)| self.teams[*room] != **team)
                    .map(|(room, team)| Action::Assign(room.clone(), team.clone())),
            );
            push_unique(&mut candidates.lines, line);
        }
    }
}

// 同分时按房间、座位、干员和完整操作序列决定试算顺序。
#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Swap {
    total: Reverse<i64>,
    production: Reverse<i64>,
    room: String,
    pos: usize,
    id: i64,
    actions: Vec<Action>,
}

impl Swap {
    fn trading(&self, model: &Model<'_>) -> bool {
        model
            .rooms
            .iter()
            .any(|r| r.kind == "TRADING" && r.id == self.room)
    }
}

#[derive(Default)]
pub(super) struct Swaps {
    ranked: Vec<Swap>,
    special: BTreeSet<i64>,
    breach: BTreeSet<i64>,
    picks: BTreeSet<(String, i64)>,
    pub(super) premium: Vec<Line>,
    pub(super) projections: usize,
}

fn speed(model: &Model<'_>, state: &mut PlayerState, kind: &str) -> i64 {
    model
        .rooms
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| room_speed(state, r))
        .sum()
}

impl Candidates {
    pub(super) fn project_swaps(
        &mut self,
        model: &Model<'_>,
        sample: &mut PlayerState,
        start: i64,
    ) -> Result<Swaps> {
        let opening = OpeningTeams::load(model, sample);
        let mut swaps = Swaps::project(model, sample, start, &opening)?;
        // 赤金紧张时，综合速度可能抵消制造增益。按两种顺序分别合并可兼容的换人。
        swaps
            .ranked
            .sort_unstable_by(|a, b| a.production.cmp(&b.production).then_with(|| a.cmp(b)));
        opening.combine(&swaps.ranked, self, |s| s.production.0);
        swaps.ranked.sort_unstable();
        opening.combine(&swaps.ranked, self, |s| s.total.0);
        swaps.add_premium(model, self);
        Ok(swaps)
    }
}

impl Swaps {
    fn project(
        model: &Model<'_>,
        sample: &mut PlayerState,
        start: i64,
        opening: &OpeningTeams,
    ) -> Result<Self> {
        let mut swaps = Self::default();
        let initial = speed(model, sample, "MANUFACTURE");
        let trade = speed(model, sample, "TRADING");
        for r in model
            .rooms
            .iter()
            .filter(|r| r.auto_assignment && r.kind != "DORMITORY")
        {
            let team = &opening.teams[&r.id];
            for id in skilled_operators(model, &r.kind) {
                if team.contains(&id) {
                    continue;
                }
                if r.kind == "TRADING" {
                    swaps.classify_trader(model, sample, id)?;
                }
                for pos in 0..team.len() {
                    let actions = opening.actions(&r.id, pos, id);
                    // 只在临时副本上测即时投影，实际心情交换、占位和订单由 evaluate 重算。
                    let mut state = sample.fork();
                    for action in &actions {
                        if let Action::Assign(slot, ids) = action {
                            state.set_value(
                                &["building", "roomSlots", slot, "charInstIds"],
                                json!(ids),
                            )?;
                        }
                    }
                    swaps.projections += 1;
                    if rules::recompute_char_scales_at(&mut state, Some(model.package), start)
                        .is_ok()
                    {
                        let production = speed(model, &mut state, "MANUFACTURE") - initial;
                        let trading = speed(model, &mut state, "TRADING") - trade;
                        swaps.ranked.push(Swap {
                            total: Reverse(production + trading),
                            production: Reverse(production),
                            room: r.id.clone(),
                            pos,
                            id,
                            actions,
                        });
                    }
                }
            }
        }
        Ok(swaps)
    }

    fn classify_trader(
        &mut self,
        model: &Model<'_>,
        sample: &mut PlayerState,
        id: i64,
    ) -> Result<()> {
        let buffs = model.operator_buffs(sample, &id.to_string(), "TRADING")?;
        if buffs
            .iter()
            .any(|b| b.buff_id.starts_with("trade_ord_against"))
        {
            self.breach.insert(id);
        }
        if buffs.iter().any(|b| {
            ["trade_ord_long", "trade_ord_closure", "trade_ord_pepe"]
                .iter()
                .any(|prefix| b.buff_id.starts_with(prefix))
        }) {
            self.special.insert(id);
        }
        Ok(())
    }

    // 固定收益和长单追加收益不会反映在即时速度中。
    fn add_premium(&mut self, model: &Model<'_>, candidates: &mut Candidates) {
        for swap in &self.ranked {
            if self.special.contains(&swap.id)
                && swap.trading(model)
                && self.picks.insert((swap.room.clone(), swap.id))
            {
                let line = with_opening(&candidates.base, &swap.actions);
                self.premium.push(line.clone());
                candidates.lines.push(line);
            }
        }
    }

    // 另一站的违约订单能增加每单消耗的赤金，减少尚未变现的库存。
    pub(super) fn paired_orders(&self, model: &Model<'_>) -> Vec<Line> {
        let mut paired = Vec::new();
        for line in &self.premium {
            let mut seen = BTreeSet::new();
            for swap in &self.ranked {
                if !self.breach.contains(&swap.id)
                    || !swap.trading(model)
                    || line[0]
                        .iter()
                        .any(|a| matches!(a, Action::Assign(slot, _) if slot == &swap.room))
                    || !seen.insert(&swap.room)
                {
                    continue;
                }
                paired.push(with_opening(line, &swap.actions));
            }
        }
        paired
    }

    pub(super) fn fill(mut self, candidates: &mut Candidates) {
        for swap in &self.ranked {
            if candidates.lines.len() >= candidates.limit || self.premium.is_empty() {
                break;
            }
            if swap.production.0 <= 0 || !self.picks.insert((swap.room.clone(), swap.id)) {
                continue;
            }
            for first in &self.premium {
                candidates.lines.push(with_opening(first, &swap.actions));
            }
        }
        for swap in self.ranked {
            if candidates.lines.len() >= candidates.limit {
                break;
            }
            if !self.picks.insert((swap.room, swap.id)) {
                continue;
            }
            candidates
                .lines
                .push(with_opening(&candidates.base, &swap.actions));
            if candidates.base.len() > 1 {
                let mut later = candidates.base.clone();
                let period = 1 + (self.picks.len() - 1) % (candidates.base.len() - 1);
                later[period].extend(swap.actions);
                candidates.lines.push(later);
            }
        }
    }
}
