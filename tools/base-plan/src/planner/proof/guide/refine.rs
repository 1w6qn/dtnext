use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use dtnext_rules_base as rules;

use super::super::room_ids;
use super::{skilled_operators, Action, Candidates, Model, Node};

impl Candidates {
    pub(super) fn staff_changes(&self, model: &Model<'_>, best: &Node) -> Result<Vec<Action>> {
        let mut state = best.state.fork();
        let mut special = Vec::new();
        let mut long = BTreeSet::new();
        let mut partners = BTreeMap::new();
        for kind in ["MANUFACTURE", "TRADING"] {
            for id in skilled_operators(model, kind) {
                let buffs = model.operator_buffs(&mut state, &id.to_string(), kind)?;
                if buffs.iter().any(|b| {
                    matches!(
                        rules::buff_group_key(&b.buff_id),
                        "manu_skill_spd1" | "manu_skill_change"
                    )
                }) {
                    special.push(id);
                }
                for b in buffs {
                    let group = rules::buff_group_key(&b.buff_id);
                    if group == "trade_ord_long" {
                        long.insert(id);
                    }
                    if matches!(
                        group,
                        "trade_ord_wt&cost"
                            | "trade_ord_spd&share"
                            | "trade_ord_spd&dorm&lv"
                            | "trade_ord_spd&gold"
                            | "trade_ord_spd&multiPar"
                            | "trade_ord_spd&cost"
                    ) {
                        partners.entry(b.buff_id).or_insert(id);
                    }
                }
            }
        }
        let mut choices = Vec::new();
        for r in model.rooms.iter().filter(|r| r.auto_assignment) {
            let team = room_ids(&mut state, &r.id);
            if r.kind == "MANUFACTURE"
                && r.seats == special.len()
                && !special.is_empty()
                && self.base.last().is_some_and(|actions| {
                    actions
                        .iter()
                        .any(|a| matches!(a, Action::Formula(slot, _, _) if *slot == r.id))
                })
            {
                choices.insert(0, Action::Assign(r.id.clone(), special.clone()));
            }
            if r.kind == "TRADING" && team.iter().any(|id| long.contains(id)) {
                for &id in partners.values() {
                    if team.contains(&id) {
                        continue;
                    }
                    for (i, old) in team.iter().enumerate() {
                        if long.contains(old) {
                            continue;
                        }
                        let mut alt = team.clone();
                        alt[i] = id;
                        choices.push(Action::Assign(r.id.clone(), alt));
                    }
                }
            }
        }
        Ok(choices)
    }

    pub(super) fn recipe_changes(&mut self, model: &Model<'_>) {
        // 即使换人后的速度相同，配方也会改变库存和在制进度。
        let budget = self.limit.div_ceil(2);
        'recipes: for (period, actions) in self.base.iter().enumerate().rev() {
            for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                let existing = actions.iter().find_map(|action| match action {
                    Action::Formula(slot, recipe, _) if slot == &room.id => Some(recipe),
                    _ => None,
                });
                for recipe in std::iter::once(None).chain(room.production.options.iter().map(Some))
                {
                    if self.lines.len() >= budget {
                        break 'recipes;
                    }
                    if existing == recipe {
                        continue;
                    }
                    let mut line = self.base.clone();
                    line[period]
                        .retain(|a| !matches!(a, Action::Formula(slot, _, _) if slot == &room.id));
                    if let Some(recipe) = recipe {
                        line[period].push(Action::Formula(room.id.clone(), recipe.clone(), None));
                    }
                    self.lines.push(line);
                }
            }
        }
    }

    pub(super) fn last_shift_changes(&mut self, choices: Vec<Action>) {
        let room_left = self.limit - self.lines.len();
        for choice in choices.into_iter().take(room_left) {
            let mut line = self.base.clone();
            if let Some(actions) = line.last_mut() {
                actions.push(choice);
                self.lines.push(line);
            }
        }
    }
}
