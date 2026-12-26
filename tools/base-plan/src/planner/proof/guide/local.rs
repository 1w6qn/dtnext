use std::{cmp::Reverse, collections::BTreeSet};

use anyhow::Result;
use dtnext_state::PlayerState;

use super::super::room_ids;
use super::{
    control_room, skilled_operators, Action, Candidates, ManufactureSpeedCeiling, Model, Node,
    Room, Shift,
};

impl Candidates {
    fn opening_state(
        &self,
        model: &Model<'_>,
        opening: &Node,
        first: Shift,
    ) -> Result<Option<PlayerState>> {
        let mut sample = opening.state.fork();
        Ok(model
            .apply_actions(&mut sample, &self.base[0], first.start)?
            .map(|_| sample))
    }

    pub(super) fn gold_routes(
        &mut self,
        model: &Model<'_>,
        opening: &Node,
        first: Shift,
        profile: &ManufactureSpeedCeiling,
        gold: &str,
    ) -> Result<()> {
        let Some(mut sample) = self.opening_state(model, opening, first)? else {
            return Ok(());
        };
        let factories: Vec<_> = model
            .rooms
            .iter()
            .filter(|r| {
                r.kind == "MANUFACTURE"
                    && r.auto_assignment
                    && r.production.options.iter().any(|id| id == gold)
            })
            .collect();
        let other = |r: &&Room| !factories.iter().any(|f| f.id == r.id);
        let reserved = model
            .rooms
            .iter()
            .filter(other)
            .flat_map(|r| room_ids(&mut sample, &r.id))
            .collect();
        let mut ranked: Vec<_> = profile
            .opening_member_rates
            .iter()
            .filter_map(|(&id, &rate)| rate.map(|r| (Reverse(r), id)))
            .collect();
        ranked.sort_unstable();
        let crews = ranked_teams(&factories, &ranked, reserved);
        if factories.is_empty() {
            return Ok(());
        }
        let mut all_gold = self.base.clone();
        for actions in &mut all_gold {
            actions.retain(|a| !matches!(a, Action::Formula(slot, _, _) if factories.iter().any(|r| r.id == *slot)));
            actions.extend(
                factories
                    .iter()
                    .map(|r| Action::Formula(r.id.clone(), gold.to_owned(), None)),
            );
        }
        if all_gold != self.base {
            self.lines.push(all_gold.clone());
        }
        if !crews.is_empty() {
            for mut candidate in [all_gold.clone(), self.base.clone()] {
                candidate[0].extend_from_slice(&crews);
                if candidate != self.base {
                    self.lines.push(candidate);
                }
            }
        }

        let Some(control) = control_room(model) else {
            return Ok(());
        };
        let mut centers = profile.control_gold.clone();
        if centers.is_empty() || centers.len() > control.seats {
            return Ok(());
        }
        let mut fixed: BTreeSet<_> = centers.iter().copied().collect();
        for old in room_ids(&mut sample, &control.id) {
            if old > 0 && centers.len() < control.seats && fixed.insert(old) {
                centers.push(old);
            }
        }
        centers.resize(control.seats, -1);
        fixed.extend(
            model
                .rooms
                .iter()
                .filter(|r| r.kind != "CONTROL" && other(r))
                .flat_map(|r| room_ids(&mut sample, &r.id)),
        );
        let crews = ranked_teams(&factories, &ranked, fixed);
        for actions in &mut all_gold {
            actions.push(Action::Assign(control.id.clone(), centers.clone()));
            actions.extend_from_slice(&crews);
        }
        self.lines.push(all_gold);
        Ok(())
    }

    // 队列和未完工批次留在原房间，整队对调也会改变结算时机。
    pub(super) fn exchange_teams(
        &mut self,
        model: &Model<'_>,
        opening: &Node,
        first: Shift,
        best: &Node,
    ) -> Result<()> {
        let cap = self.lines.len() + (self.limit / 3).min(12);
        let Some(mut sample) = self.opening_state(model, opening, first)? else {
            return Ok(());
        };
        for (period, state) in [(1, &mut best.state.fork()), (0, &mut sample)] {
            for kind in ["TRADING", "MANUFACTURE"] {
                let rooms: Vec<_> = model
                    .rooms
                    .iter()
                    .filter(|r| r.auto_assignment && r.kind == kind)
                    .collect();
                for (i, a) in rooms.iter().enumerate() {
                    for b in &rooms[i + 1..] {
                        if self.lines.len() >= cap || a.seats != b.seats {
                            continue;
                        }
                        let x = room_ids(state, &a.id);
                        let y = room_ids(state, &b.id);
                        if x == y {
                            continue;
                        }
                        let mut candidate = self.base.clone();
                        candidate[period].push(Action::Assign(a.id.clone(), y));
                        candidate[period].push(Action::Assign(b.id.clone(), x));
                        self.lines.push(candidate);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn trade_pairs(&mut self, model: &Model<'_>, best: &Node) -> Result<()> {
        let mut state = best.state.fork();
        let mut law = Vec::new();
        let mut against = Vec::new();
        let mut long = Vec::new();
        let mut warmup = Vec::new();
        for id in skilled_operators(model, "TRADING") {
            let buffs = model.operator_buffs(&mut state, &id.to_string(), "TRADING")?;
            for (prefix, candidates) in [
                ("trade_ord_law", &mut law),
                ("trade_ord_against", &mut against),
                ("trade_ord_long", &mut long),
                ("trade_ord_wt&cost", &mut warmup),
            ] {
                if buffs.iter().any(|b| b.buff_id.starts_with(prefix)) {
                    candidates.push(id);
                }
            }
        }
        let pairs = [(law, against), (long, warmup)];
        let cap = (self.lines.len() + 8).min(self.limit);
        'supply: for r in model
            .rooms
            .iter()
            .filter(|r| r.auto_assignment && r.kind == "TRADING" && r.seats >= 2)
        {
            let original = room_ids(&mut state, &r.id);
            for (primary, secondary) in &pairs {
                let Some(&a) = primary.first() else { continue };
                for &b in secondary.iter().filter(|&&b| b != a).take(2) {
                    if self.lines.len() >= cap {
                        break 'supply;
                    }
                    let mut team = vec![a, b];
                    team.extend(
                        original
                            .iter()
                            .copied()
                            .filter(|&c| c > 0 && c != a && c != b)
                            .take(r.seats - 2),
                    );
                    team.resize(r.seats, -1);
                    let mut candidate = self.base.clone();
                    candidate[1].push(Action::Assign(r.id.clone(), team.clone()));
                    self.lines.push(candidate);
                    if self.lines.len() < cap {
                        let mut candidate = self.base.clone();
                        for actions in &mut candidate {
                            actions.push(Action::Assign(r.id.clone(), team.clone()));
                        }
                        self.lines.push(candidate);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn remove_actions(&mut self) {
        'shifts: for (i, actions) in self.base.iter().enumerate().rev() {
            for j in 0..actions.len() {
                if self.lines.len() == self.limit {
                    break 'shifts;
                }
                let mut candidate = self.base.clone();
                candidate[i].remove(j);
                self.lines.push(candidate);
            }
        }
    }
}

fn ranked_teams(
    factories: &[&Room],
    ranked: &[(Reverse<i64>, i64)],
    mut reserved: BTreeSet<i64>,
) -> Vec<Action> {
    let mut assignments = Vec::new();
    for room in factories {
        let crew: Vec<_> = ranked
            .iter()
            .map(|&(_, id)| id)
            .filter(|id| !reserved.contains(id))
            .take(room.seats)
            .collect();
        reserved.extend(crew.iter().copied());
        if crew.len() == room.seats {
            assignments.push(Action::Assign(room.id.clone(), crew));
        }
    }
    assignments
}
