use super::*;

#[derive(Default)]
struct WitnessRecipes {
    first_mask: Option<usize>,
    terminal_masks: Option<u32>,
}

impl ProofPlan<'_> {
    // 即使从已有游标继续，也须独立检查证书是否会被剪枝。
    pub(super) fn audit(
        &self,
        model: &mut Model<'_>,
        bounds: &RootBounds,
        env: &Envelope,
        best: &Node,
    ) -> Result<bool> {
        let rank = model.rank(best, true);
        let mut state = self.opening.fork();
        let mut repeat_ban = None;
        let mut recipes = WitnessRecipes::default();
        let opening_gold = bounds.opening_gold.as_ref();
        let opening_premium = bounds.opening_premium();
        let mut verified_visits = 0;
        for (i, step) in best.witness.choices().into_iter().enumerate() {
            if expired(self.deadline) {
                break;
            }
            if let Some(req) = opening_gold {
                verify_gold(model, &mut state.state, step, req, i)?;
            }
            let observed_probe =
                recipes.probe(model, &mut state.state, step, bounds, rank, self.shifts, i)?;
            let selection = work::OpeningConstraint {
                actions: &step.actions,
                exact_recipes: true,
                fixed_traders: true,
                fixed_factory_prefix: None,
            };
            let cap = self.ceiling_at(model, &state, env, i, Some(selection));
            ensure!(
                cap.possible && rank <= cap.rank,
                "proof action-conditioned bound contradicted by a replayed witness at period {}",
                i + 1
            );
            let final_premium = self.witness_premium(model, &mut state, env, bounds, i, &cap, rank);
            let premium = if i == 0 {
                opening_premium
                    .filter(|p| p.first_new_required > 0)
                    .map(|prem| (prem.holder, prem.first_new_required))
            } else {
                final_premium
                    .as_ref()
                    .map(|(holder, need, _)| (*holder, *need))
            };
            verify_crew(
                model,
                &mut state.state,
                step,
                env,
                premium,
                self.shifts[i],
                i,
            )?;
            state = self.evaluate_visit(
                model,
                state,
                i,
                step,
                env,
                premium,
                observed_probe,
                &mut recipes,
            )?;
            verified_visits += 1;
            if let Some((holder, _, stations)) = final_premium {
                ensure!(
                    stations
                        .iter()
                        .any(|id| room_ids(&mut state.state, id).contains(&holder)),
                    "verified witness contradicts the required final premium station"
                );
            }
            if i == 0 {
                repeat_ban = Frame::repeat_premium_ban(opening_gold, &mut state.state);
            } else if i == 1 {
                if let Some((holder, slot)) = &repeat_ban {
                    ensure!(
                        !room_ids(&mut state.state, slot).contains(holder),
                        "verified witness contradicts the two-visit premium work bound"
                    );
                }
            }
        }
        Ok(verified_visits == self.shifts.len())
    }

    fn witness_premium(
        &self,
        model: &Model<'_>,
        state: &mut Node,
        env: &Envelope,
        bounds: &RootBounds,
        i: usize,
        cap: &Ceiling,
        rank: Rank,
    ) -> Option<FinalPremium> {
        if i != 1 {
            return None;
        }
        let shift = self.shifts[i];
        let mut final_premium = bounds.opening_premium().and_then(|prem| {
            env.required_final_premium_stations(model, prem, state, shift, &self.pool)
        });
        if self.shifts.len() == 2 {
            let already = final_premium.as_ref().map_or(0, |p| p.1);
            let cash = env.final_premiums_from_real_cash_and_gold(
                model,
                state,
                shift,
                &self.pool,
                cap.qualified_gold_upper,
                bounds
                    .ceiling
                    .as_ref()
                    .map(|root| root.qualified_gold_upper),
                already,
            );
            merge_final_premium(&mut final_premium, cash);
            let score =
                env.final_premium_stations_for_score(model, state, shift, &self.pool, cap, rank);
            merge_final_premium(&mut final_premium, score);
        }
        final_premium
    }

    fn evaluate_visit(
        &self,
        model: &mut Model<'_>,
        mut state: Node,
        i: usize,
        step: &Choice,
        env: &Envelope,
        premium: Option<(i64, i64)>,
        observed_probe: Option<FactoryProbe<'_>>,
        recipes: &mut WitnessRecipes,
    ) -> Result<Node> {
        let shift = self.shifts[i];
        let before_experience = state.exp;
        let known_trade =
            premium
                .zip(env.long_orders.as_ref())
                .and_then(|((holder, need), bound)| {
                    trade_opening::TradeOpening::capture(&mut state.state, holder, need, shift)
                        .map(|probe| (bound, probe))
                });
        let frame = Frame::new(model, state, &self.pool, shift, self.terminal(i))?;
        let mut would_cut = false;
        let mut would_cut_trade = false;
        let child = if observed_probe.is_some() || known_trade.is_some() {
            let mut observer = |state: &mut PlayerState| {
                if let Some(probe) = observed_probe {
                    let observed = probe.observe(state, shift.start);
                    would_cut = !observed.viable;
                    if i == 0 {
                        recipes.terminal_masks = observed.terminal_masks;
                    }
                }
                would_cut_trade = known_trade
                    .as_ref()
                    .is_some_and(|(bound, probe)| probe.excludes(bound, state));
                true
            };
            frame.evaluate_with_opening(
                model,
                step.clone(),
                shift,
                self.budget,
                Some(&mut observer),
            )?
        } else {
            frame.evaluate(model, step.clone(), shift, self.budget)?
        };
        let state =
            child.ok_or_else(|| anyhow::anyhow!("witness failed repeated prefix evaluation"))?;
        let quantum = env.experience_quantum(model);
        ensure!(
            quantum <= 0
                || state
                    .exp
                    .checked_sub(before_experience)
                    .is_some_and(|delta| delta.rem_euclid(quantum) == 0),
            "verified witness contradicts the experience-batch lattice at period {}",
            i + 1
        );
        ensure!(
            !would_cut,
            "verified witness contradicts the measured opening factory limit in period {}",
            i + 1
        );
        ensure!(
            !would_cut_trade,
            "verified witness contradicts the measured opening trade limit in period {}",
            i + 1
        );
        Ok(state)
    }
}

fn verify_gold(
    model: &Model<'_>,
    state: &mut PlayerState,
    step: &Choice,
    req: &GoldRequirement,
    i: usize,
) -> Result<()> {
    for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
        ensure!(
            gold_recipe_at_start(model, state, room, &step.actions) == Some(true),
            "verified witness contradicts the required Gold recipes"
        );
    }
    let Some(plan) = req.production.as_ref().filter(|_| i == 0) else {
        return Ok(());
    };
    let fixed: [Vec<i64>; 3] = std::array::from_fn(|idx| {
        let id = &plan.rooms[idx];
        let mut team = step
            .assigned_crew(id)
            .map(<[i64]>::to_vec)
            .unwrap_or_else(|| room_ids(state, id));
        team.resize(3, -1);
        team
    });
    ensure!(
        req.factory_prefixes_can_pack(&fixed),
        "verified witness contradicts joint two-visit Gold work"
    );
    if let Some(rows) = req.first_trade_factory_footprints.as_ref() {
        ensure!(
            rows.iter().any(|reserved| {
                !fixed.iter().flatten().any(|id| reserved.contains(id))
                    && req
                        .packing_key_excluding(&fixed, reserved)
                        .is_none_or(|key| req.packing_can_finish(&key))
            }),
            "verified witness contradicts joint opening Trade and Gold staffing"
        );
    }
    Ok(())
}

impl WitnessRecipes {
    fn probe<'a>(
        &mut self,
        model: &Model<'_>,
        state: &mut PlayerState,
        step: &Choice,
        bounds: &'a RootBounds,
        rank: Rank,
        shifts: &[Shift],
        i: usize,
    ) -> Result<Option<FactoryProbe<'a>>> {
        let Some((cases, work)) = bounds.recipes().zip(bounds.work()) else {
            return Ok(None);
        };
        let Some(mask) = work.opening_mask(model, state, &step.actions) else {
            return Ok(None);
        };
        let rates = match i {
            0 => {
                self.first_mask = Some(mask);
                cases
                    .minimum_opening_rates
                    .as_ref()
                    .and_then(|rows| rows.get(mask)?.as_ref())
            }
            1 => {
                ensure!(
                    self.terminal_masks.is_none_or(
                        |bits| mask >= u32::BITS as usize || bits & (1_u32 << mask) != 0
                    ),
                    "verified witness uses a terminal recipe excluded by observed opening work"
                );
                if let Some(upper) = self
                    .first_mask
                    .and_then(|first| cases.final_by_opening.as_ref()?.get(first)?.get(mask))
                {
                    ensure!(
                        upper.is_some_and(|hi| rank <= hi),
                        "verified witness exceeds the recipe trajectory bound"
                    );
                }
                self.first_mask.and_then(|first| {
                    cases
                        .minimum_final_rates
                        .as_ref()?
                        .get(first)?
                        .get(mask)?
                        .as_ref()
                })
            }
            _ => None,
        };
        let Some(rates) = rates else { return Ok(None) };
        let pairs = if i == 0 {
            cases
                .minimum_first_rates_by_pair
                .as_ref()
                .and_then(|rows| rows.get(mask))
                .map(Vec::as_slice)
        } else {
            None
        };
        for room in model.rooms.iter().filter(|room| room.kind == "MANUFACTURE") {
            let Some(need) = work
                .factory_index(&room.id)
                .and_then(|index| rates.get(index))
            else {
                continue;
            };
            if *need <= 0 {
                continue;
            }
            let current = room_ids(state, &room.id);
            let team = step.assigned_crew(&room.id).unwrap_or(&current);
            ensure!(
                work.opening_crew_peak(state, &room.id, team, shifts[i].start)
                    .is_none_or(|cap| cap >= *need),
                "verified witness violates factory work ceiling in period {}",
                i + 1
            );
        }
        Ok(Some(FactoryProbe {
            work,
            mask,
            rates,
            pairs,
        }))
    }
}

fn verify_crew(
    model: &Model<'_>,
    state: &mut PlayerState,
    step: &Choice,
    env: &Envelope,
    premium: Option<(i64, i64)>,
    shift: Shift,
    i: usize,
) -> Result<()> {
    let Some(((holder, need), bound)) = premium.zip(env.long_orders.as_ref()) else {
        return Ok(());
    };
    let Some(clock) = bound.crew_order_clock(state, shift.start, shift.end - shift.start) else {
        return Ok(());
    };
    for room in model.rooms.iter().filter(|r| r.kind == "TRADING") {
        let initial = room_ids(state, &room.id);
        let chosen = step.assigned_crew(&room.id).unwrap_or(&initial);
        if !chosen.contains(&holder) {
            continue;
        }
        let old = state.get_f64(&["building", "rooms", "TRADING", &room.id, "buff", "speed"]);
        let cap = old.and_then(|speed| {
            bound.crew_orders_at_most(&clock, state, &room.id, &initial, chosen, speed)
        });
        ensure!(
            cap.is_none_or(|cap| cap >= need),
            "verified witness violates fixed trade crew order bound at period {}",
            i + 1
        );
    }
    Ok(())
}
