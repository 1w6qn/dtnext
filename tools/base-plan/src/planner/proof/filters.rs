use super::*;

#[derive(Default)]
pub(super) struct GoldRecipeFilter {
    pub(super) axes: Vec<(usize, BTreeSet<usize>)>,
    pub(super) impossible: bool,
}

pub(super) fn gold_recipe_at_start(
    model: &Model<'_>,
    state: &mut PlayerState,
    room: &Room,
    actions: &[Action],
) -> Option<bool> {
    let explicit = actions.iter().rev().find_map(|action| match action {
        Action::Formula(slot, recipe, _) if slot == &room.id => Some(recipe.as_str()),
        _ => None,
    });
    let stored;
    let id = if let Some(recipe) = explicit.or(room.production.mandatory.as_deref()) {
        recipe
    } else {
        stored = current_formula(state, &room.id)?;
        stored.as_str()
    };
    Some(model.formulas.get(id)?.item_id == GOLD_BAR)
}

fn gold_recipe_digits(default: bool, choices: impl IntoIterator<Item = bool>) -> BTreeSet<usize> {
    std::iter::once(default)
        .chain(choices)
        .enumerate()
        .filter_map(|(digit, gold)| gold.then_some(digit))
        .collect()
}

pub(super) struct FactoryPairs<'a> {
    pub(super) rows: &'a [Option<Vec<i64>>],
    pub(super) projections: &'a [Option<work::ImprovementPair>],
    pub(super) caps: [Option<i64>; 3],
    pub(super) compatible: u32,
}

impl FactoryPairs<'_> {
    pub(super) fn observe(&mut self, station: usize, cap: i64) -> bool {
        self.compatible = work::filter_factory_pairs(self.rows, self.compatible, station, cap);
        let Some(out) = self.caps.get_mut(station) else {
            return false;
        };
        *out = Some(out.map_or(cap, |prior| prior.min(cap)));
        true
    }

    pub(super) fn filter_batches(&mut self) {
        for (i, row) in self.projections.iter().enumerate() {
            let mask = 1_u32 << i;
            if self.compatible & mask != 0
                && row.as_ref().is_some_and(|pair| !pair.fits(&self.caps))
            {
                self.compatible &= !mask;
            }
        }
    }

    pub(super) fn limit(&mut self, station: usize, cap: i64) {
        if self.observe(station, cap) {
            self.filter_batches();
        }
    }
}

pub(super) fn combine_factory_floors(
    previous: Option<Vec<Option<Vec<i64>>>>,
    actual: Option<&[Option<Vec<i64>>]>,
) -> Option<Vec<Option<Vec<i64>>>> {
    let Some(actual) = actual else {
        return previous;
    };
    let Some(mut previous) = previous else {
        return Some(actual.to_vec());
    };
    if previous.len() != actual.len() {
        return Some(previous);
    }
    for (left, right) in previous.iter_mut().zip(actual) {
        let Some(right) = right else {
            continue;
        };
        match left {
            Some(left) if left.len() == right.len() => {
                for (l, r) in left.iter_mut().zip(right) {
                    *l = (*l).max(*r);
                }
            }
            None => *left = Some(right.clone()),
            _ => {} // Inconsistent dimensions cannot justify a stronger cut.
        }
    }
    Some(previous)
}

pub(super) fn changes_upper(
    mut upper: candidates::Rank,
    existing: usize,
    guaranteed: usize,
) -> candidates::Rank {
    upper.4 = upper.4.min(-(existing as i128) - guaranteed as i128);
    upper
}

pub(super) fn recipe_trajectory_blocked(
    row: &[Option<candidates::Rank>],
    mask: Option<usize>,
    incumbent: Option<candidates::Rank>,
) -> bool {
    mask.and_then(|index| row.get(index))
        .is_some_and(|upper| upper.is_none_or(|rank| incumbent.is_some_and(|old| rank <= old)))
}

impl Frame {
    pub(super) fn staff_offset(&self) -> usize {
        if self.choices_first {
            self.choices.len()
        } else {
            0
        }
    }

    pub(super) fn recipe_prefix_digit(&self) -> Option<usize> {
        if self.choices_first {
            self.choices.len().checked_sub(1)
        } else {
            None
        }
    }

    pub(super) fn factory_digits(&self) -> Vec<(String, usize)> {
        let mut end = self.staff_offset();
        let mut positions = Vec::new();
        for room in &self.rooms {
            end += room.current.len();
            if room.manufacturing && end > 0 {
                positions.push((room.id.clone(), end - 1));
            }
        }
        positions
    }

    pub(super) fn last_production_digit(&self) -> Option<usize> {
        let mut end = self.staff_offset();
        let mut last = None;
        for room in &self.rooms {
            end += room.current.len();
            if room.production && end > 0 {
                last = Some(end - 1);
            }
        }
        last
    }

    pub(super) fn require_gold_recipes(&mut self, model: &Model<'_>) {
        if !self.choices_first {
            return;
        }
        let mut filter = GoldRecipeFilter::default();
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            let Some(default) = gold_recipe_at_start(model, &mut self.node.state, room, &[]) else {
                return;
            };
            if let Some((index, choices)) = self.choices.iter().enumerate().find(|(_, row)| {
                row.first()
                    .is_some_and(|a| matches!(a, Action::Formula(slot, _, _) if slot == &room.id))
            }) {
                let Some(gold) = choices
                    .iter()
                    .map(|a| {
                        gold_recipe_at_start(
                            model,
                            &mut self.node.state,
                            room,
                            std::slice::from_ref(a),
                        )
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                let allowed = gold_recipe_digits(default, gold);
                if allowed.len() != choices.len() + 1 {
                    filter.axes.push((index, allowed));
                }
            } else if !default {
                filter.impossible = true;
            }
        }
        self.gold_recipes = Some(filter);
    }

    pub(super) fn repeat_premium_ban(
        req: Option<&gold_requirement::GoldRequirement>,
        state: &mut PlayerState,
    ) -> Option<(i64, String)> {
        req?.first_premium.as_ref()?.repeat_ban(state)
    }
}
