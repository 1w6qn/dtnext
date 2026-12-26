use super::*;

pub(super) struct Branches<'a> {
    plan: &'a ProofPlan<'a>,
    bounds: &'a RootBounds,
    root_recipes: Option<(&'a [Vec<Option<Rank>>], &'a work::Work)>,
}

pub(super) enum Step {
    Candidate(Choice, Option<Vec<usize>>),
    Pruned,
    Exhausted,
    Interrupted {
        cutoff: &'static str,
        remaining: Option<Rank>,
    },
}

struct Prefixes {
    factory: Vec<(String, usize)>,
    production: Option<usize>,
    recipe: Option<usize>,
}

pub(super) struct Child {
    pub(super) node: Node,
    pub(super) recipes: TerminalRecipes,
    pub(super) factory_floors: Option<Vec<Option<Vec<i64>>>>,
}

pub(super) struct TerminalRecipes {
    ranks: Option<Vec<Option<Rank>>>,
    observed: Option<u32>,
}

impl TerminalRecipes {
    pub(super) fn allowed_ranks(mut self) -> Option<Vec<Option<Rank>>> {
        if let Some((ranks, allowed)) = self.ranks.as_mut().zip(self.observed) {
            if ranks.len() <= u32::BITS as usize {
                for (i, rank) in ranks.iter_mut().enumerate() {
                    if allowed & (1_u32 << i) == 0 {
                        *rank = None;
                    }
                }
            }
        }
        self.ranks
    }
}

impl<'a> Branches<'a> {
    pub(super) fn new(plan: &'a ProofPlan<'a>, bounds: &'a RootBounds) -> Self {
        let root_recipes = if plan.order >= 4 && !plan.resumed() {
            bounds
                .recipes()
                .and_then(|c| c.final_by_opening.as_deref())
                .zip(bounds.work())
        } else {
            None
        };
        Self {
            plan,
            bounds,
            root_recipes,
        }
    }

    pub(super) fn next(
        &self,
        model: &Model<'_>,
        depth: usize,
        frame: &mut Frame,
        incumbent: &Incumbent,
        stats: &mut Evaluations,
    ) -> Step {
        let deadline = self.plan.deadline;
        let limit = self.plan.request.limit;
        let shifts = self.plan.shifts;
        let envelope = &self.bounds.envelope;
        let ceiling = &self.bounds.ceiling;
        let remaining = frame.remaining_ceiling();
        let remaining_staff = model.staff_limit(&frame.node);
        let at_limit = expired(deadline) || (limit != 0 && stats.evaluated >= limit);
        let saved_cursor = at_limit.then(|| (frame.digits.clone(), frame.done));
        let cases = if depth == 0 {
            ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref())
        } else {
            frame.recipe_cases.as_ref()
        };
        let factory_prefix = if cases.is_some() {
            frame.factory_digits()
        } else {
            Vec::new()
        };
        let production_prefix =
            if cases.is_some() && envelope.as_ref().is_some_and(|e| e.long_orders.is_some()) {
                frame.last_production_digit()
            } else {
                None
            };
        let recipe_prefix = cases.and_then(|_| frame.recipe_prefix_digit());
        let grouped =
            recipe_prefix.is_some() || !factory_prefix.is_empty() || production_prefix.is_some();
        let Some((choice, ticket)) = frame.next_with_cursor(
            &self.plan.pool,
            remaining_staff,
            grouped || self.plan.scoped(),
            envelope
                .as_ref()
                .and_then(|env| env.long_orders.as_ref())
                .map(|bound| {
                    (
                        bound,
                        shifts[depth].start,
                        shifts[depth].end - shifts[depth].start,
                    )
                }),
            self.root_recipes.map(|(_, work)| {
                (
                    model,
                    work,
                    incumbent.best.as_ref().map(|old| model.rank(old, true)),
                )
            }),
            ceiling
                .as_ref()
                .and_then(|n| (depth == 0).then_some(n.recipe_cases.as_ref()).flatten())
                .map(|c| c.ranks.as_slice()),
            deadline,
        ) else {
            if frame.done {
                return Step::Exhausted;
            }
            if let Some((digits, done)) = saved_cursor {
                frame.digits = digits;
                frame.done = done;
            }
            return Step::Interrupted {
                cutoff: "deadline",
                remaining,
            };
        };
        if let Some((digits, done)) = saved_cursor {
            frame.digits = digits;
            frame.done = done;
            let cutoff = if expired(deadline) {
                "deadline"
            } else {
                "budget"
            };
            return Step::Interrupted { cutoff, remaining };
        }
        let prefixes = Prefixes {
            factory: factory_prefix,
            production: production_prefix,
            recipe: recipe_prefix,
        };
        if self.dominated(
            model,
            depth,
            frame,
            incumbent,
            stats,
            &choice,
            ticket.as_deref(),
            prefixes,
        ) {
            Step::Pruned
        } else {
            Step::Candidate(choice, ticket)
        }
    }

    fn dominated(
        &self,
        model: &Model<'_>,
        depth: usize,
        frame: &mut Frame,
        incumbent: &Incumbent,
        stats: &mut Evaluations,
        choice: &Choice,
        ticket: Option<&[usize]>,
        prefixes: Prefixes,
    ) -> bool {
        let cases = if depth == 0 {
            self.bounds.recipes()
        } else {
            frame.recipe_cases.as_ref()
        };
        if let Some((cases, work)) = cases.zip(self.bounds.work()) {
            let mask = work.opening_mask(model, &mut frame.node.state, &choice.actions);
            if mask
                .and_then(|mask| cases.ranks.get(mask))
                .is_some_and(|cap| {
                    cap.is_none_or(|upper| {
                        incumbent
                            .best
                            .as_ref()
                            .is_some_and(|old| upper <= model.rank(old, true))
                    })
                })
            {
                stats.recipe_pruned += 1;
                if let Some((end, before)) = prefixes.recipe.zip(ticket) {
                    frame.skip_prefix(before, end);
                    stats.recipe_prefix_pruned += 1;
                }
                return true;
            }
        }
        let Some(env) = self
            .bounds
            .envelope
            .as_ref()
            .filter(|_| cases.is_some() || frame.recipe_cases.is_some())
        else {
            return false;
        };
        let incumbent_rank = incumbent.best.as_ref().map(|old| model.rank(old, true));
        let dominated = |cap: Option<Rank>| {
            cap.is_none_or(|rank| incumbent_rank.is_some_and(|old| rank <= old))
        };
        let mut project =
            |frame: &mut Frame, fixed: Option<&[String]>, prefix: Option<&[usize]>| {
                let cache_id = fixed.and_then(|_| prefix.map(|digits| digits.len()));
                if let Some(key) = prefix {
                    if let Some((_, cap)) = frame
                        .prefix_limits
                        .get(&cache_id)
                        .filter(|(digits, _)| digits.as_slice() == key)
                    {
                        return *cap;
                    }
                }
                let selection = work::OpeningConstraint {
                    actions: &choice.actions,
                    exact_recipes: prefix.is_none() || frame.choices_first,
                    fixed_traders: fixed.is_none(),
                    fixed_factory_prefix: fixed,
                };
                let group = self
                    .plan
                    .ceiling_at(model, &frame.node, env, depth, Some(selection));
                if fixed.is_none() {
                    stats.first_boundary.observe_trade(depth, &group);
                }
                let cap = group.possible.then_some(group.rank);
                // 只有配方排在座次前，固定前缀的上界才与未枚举的后缀无关。
                if let Some(key) = prefix.filter(|_| frame.choices_first) {
                    frame.prefix_limits.insert(cache_id, (key.to_vec(), cap));
                }
                cap
            };
        let mut exact_group_checked = false;
        if let Some(before) = ticket {
            let mut fixed = Vec::new();
            let mut empty = false;
            let mut cut = None;
            for (id, end) in &prefixes.factory {
                fixed.push(id.clone());
                empty |= choice.actions.iter().any(|a| matches!(a, Action::Assign(slot, ids) if slot == id && ids.iter().all(|&id| id <= 0)));
                if !empty && fixed.len() < prefixes.factory.len() {
                    continue;
                }
                if dominated(project(frame, Some(&fixed), Some(&before[..=*end]))) {
                    stats.partial_factory_pruned +=
                        usize::from(fixed.len() < prefixes.factory.len());
                    cut = Some(*end);
                    break;
                }
            }
            if let Some(end) = cut {
                frame.skip_prefix(before, end);
                stats.opening_cohort_pruned += 1;
                return true;
            }
            if let Some(end) = prefixes.production {
                if dominated(project(frame, None, Some(&before[..=end]))) {
                    frame.skip_prefix(before, end);
                    stats.production_cohort_pruned += 1;
                    return true;
                }
                exact_group_checked = frame.choices_first;
            }
        }
        if !exact_group_checked && dominated(project(frame, None, None)) {
            stats.opening_staff_pruned += 1;
            return true;
        }
        false
    }

    pub(super) fn evaluate(
        &self,
        model: &mut Model<'_>,
        depth: usize,
        frame: &mut Frame,
        choice: Choice,
        stats: &mut Evaluations,
    ) -> Result<Option<Child>> {
        let shifts = self.plan.shifts;
        let budget = self.plan.budget;
        let root_recipes = self.root_recipes;
        let first_boundary = &mut stats.first_boundary;
        stats.evaluated += 1;
        stats.per_shift[depth] += 1;
        if depth == 0 {
            first_boundary.simulated_openings += 1;
        }
        let first_mask = if depth == 0 {
            root_recipes.and_then(|(_, work)| {
                work.opening_mask(model, &mut frame.node.state, &choice.actions)
            })
        } else {
            None
        };
        let next_recipe_ranks = first_mask
            .and_then(|mask| root_recipes?.0.get(mask))
            .cloned();
        let factory_floors = first_mask
            .and_then(|mask| {
                self.bounds
                    .recipes()?
                    .minimum_final_rates
                    .as_ref()?
                    .get(mask)
            })
            .cloned();
        let rate_probe = root_recipes.and_then(|(_, work)| {
            let masks = frame.opening_factory_minimums.as_ref()?;
            let mask = work.opening_mask(model, &mut frame.node.state, &choice.actions)?;
            let rates = masks.get(mask)?.as_deref()?;
            let pairs = frame
                .first_factory_pairs
                .as_ref()
                .and_then(|rows| rows.get(mask))
                .map(Vec::as_slice);
            (pairs.is_some() || rates.iter().any(|need| *need > 0)).then_some(FactoryProbe {
                work,
                mask,
                rates,
                pairs,
            })
        });
        let trade_cap = self
            .bounds
            .envelope
            .as_ref()
            .and_then(|e| e.long_orders.as_ref());
        let needed_trade = frame.premium_crew();
        let trade_probe = trade_cap
            .zip(needed_trade)
            .and_then(|(bound, (holder, need))| {
                trade_opening::TradeOpening::capture(
                    &mut frame.node.state,
                    holder,
                    need,
                    shifts[depth],
                )
                .map(|probe| (bound, probe))
            });
        let mut opening_cut = false;
        let mut trade_cut = false;
        let mut observed_terminal_masks = None;
        let child = if rate_probe.is_some() || trade_probe.is_some() {
            let mut observer = |state: &mut PlayerState| {
                if let Some(probe) = rate_probe {
                    let observed = probe.observe(state, shifts[depth].start);
                    opening_cut = !observed.viable;
                    observed_terminal_masks = observed.terminal_masks;
                }
                if !opening_cut {
                    if let Some((bound, probe)) = &trade_probe {
                        if depth == 0 {
                            first_boundary.post_action_trade_checks += 1;
                        }
                        trade_cut = probe.excludes(bound, state);
                        if depth == 0 && trade_cut {
                            first_boundary.post_action_trade_cuts += 1;
                        }
                    }
                }
                !opening_cut && !trade_cut
            };
            frame.evaluate_with_opening(
                model,
                choice,
                shifts[depth],
                budget,
                Some(&mut observer),
            )?
        } else {
            frame.evaluate(model, choice, shifts[depth], budget)?
        };
        let Some(child) = child else {
            if depth == 0 {
                first_boundary.rejected_openings += 1;
            }
            if opening_cut {
                stats.prunes.post_action_factory =
                    stats.prunes.post_action_factory.saturating_add(1);
                stats.pruned += 1;
            } else if trade_cut {
                stats.prunes.premium_crew_order = stats.prunes.premium_crew_order.saturating_add(1);
                stats.pruned += 1;
            } else {
                stats.rejected += 1;
            }
            return Ok(None);
        };
        Ok(Some(Child {
            node: child,
            factory_floors,
            recipes: TerminalRecipes {
                ranks: next_recipe_ranks,
                observed: observed_terminal_masks,
            },
        }))
    }
}
