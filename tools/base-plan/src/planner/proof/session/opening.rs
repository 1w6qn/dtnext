use super::*;

fn shared_calculation<T: Clone>(
    cache: Option<&RefCell<Option<Option<T>>>>,
    compute: impl FnOnce() -> Option<T>,
) -> Option<T> {
    let Some(cache) = cache else { return compute() };
    if let Some(previous) = cache.borrow().as_ref() {
        return previous.clone();
    }
    let value = compute();
    *cache.borrow_mut() = Some(value.clone());
    value
}

impl ProofPlan<'_> {
    pub(super) fn root_bounds(&self, model: &mut Model<'_>, initial: &Node) -> Result<RootBounds> {
        let preparation = self.request.preparation.as_deref();
        let shifts = self.shifts;
        let deadline = self.deadline;
        let pool = &self.pool;
        let envelope = if self.request.unpruned {
            None
        } else {
            let build = || envelope::Envelope::new(model, &mut initial.state.fork(), shifts);
            if let Some(cache) = preparation {
                cache.get_or_build(&self.request.binding, build)?
            } else {
                build().map(Rc::new)
            }
        };
        if let Some(env) = envelope.as_ref().filter(|_| self.order >= 4) {
            env.certify_role_free_root_premium_upper(model, initial, shifts, pool, deadline);
        }
        let opening_gold = envelope
            .as_ref()
            .filter(|_| self.order >= 4)
            .and_then(|env| {
                shared_calculation(preparation.map(|p| &p.gold_requirement), || {
                    let mut required =
                        env.gold_opening_requirement(model, initial, shifts, pool)?;
                    required.station_roles = required.build_station_roles(pool, deadline);
                    required.first_trade_factory_footprints = env
                        .joint_first_trade_factory_footprints(
                            model, initial, shifts, pool, &required, deadline,
                        );
                    Some(required)
                })
            });
        let mut opening_gold_diagnostic = gold_diagnostics(opening_gold.as_ref());
        let ceiling = envelope.as_ref().map(|e| {
            e.ceiling(
                model,
                initial,
                self.visits[0],
                shifts,
                self.seconds[0],
                true,
                None,
            )
        });
        if let Some(preparation) = preparation {
            preparation.record_recipes(ceiling.as_ref());
        }
        let independent_opening_trade = if self.order >= 4
            && !self.resumed()
            && model.options.min_lmd > 0
            && opening_gold
                .as_ref()
                .is_none_or(|g| g.first_premium.is_none())
        {
            shared_calculation(preparation.map(|p| &p.independent_opening_trade), || {
                envelope.as_ref()?.independent_visit_premiums(
                    model,
                    initial,
                    shifts,
                    pool,
                    ceiling.as_ref()?.qualified_gold_upper,
                    deadline,
                )
            })
        } else {
            None
        };
        record_trade(
            &mut opening_gold_diagnostic,
            independent_opening_trade.as_ref(),
            ceiling.as_ref(),
        );
        if let Some(prep) = preparation {
            *prep.opening_gold_diagnostics.borrow_mut() = Some(opening_gold_diagnostic.clone());
        }
        if let Some(top) = &ceiling {
            self.check_targets(model, initial, top)?;
        }
        Ok(RootBounds {
            envelope,
            ceiling,
            opening_gold,
            independent_opening_trade,
            opening_gold_diagnostic,
            used_comparison_work: false,
        })
    }

    fn check_targets(&self, model: &mut Model<'_>, initial: &Node, top: &Ceiling) -> Result<()> {
        if self.scoped()
            && (!top.possible
                || model
                    .targets(&top.top)
                    .iter()
                    .any(|(_, goal, upper)| goal > upper))
        {
            let mut frame = self.frame(model, initial.fork(), 0)?;
            let scope = self.request.root_cell.as_ref().expect("scoped frame");
            frame.enter_cell(scope)?;
            let tail_radices = if self.tail().is_some() {
                Some(self.validate_terminal_shape(model, initial, scope)?)
            } else {
                None
            };
            return Err(EmptyCell {
                version: self.order,
                binding: self.request.binding.clone(),
                scope: scope.clone(),
                radices: frame.radix,
                evaluated: usize::from(tail_radices.is_some()),
                tail_radices,
                first_boundary: FirstTurnBoundary::default(),
                prunes: Prunes::default(),
            }
            .into());
        }
        for (target, goal, upper) in model.targets(&top.top) {
            ensure!(
                goal <= upper,
                "no feasible joint schedule: {target} target {goal} exceeds production upper bound {upper}"
            );
        }
        ensure!(
            top.possible,
            "no feasible joint schedule: production cannot meet all targets simultaneously"
        );
        Ok(())
    }

    // 只有经无条件上界核验的参考解，才能用于约束严格更优的排班。
    pub(super) fn compare_work(&self, model: &Model<'_>, bounds: &mut RootBounds, reference: Rank) {
        let Some((env, original)) = bounds.envelope.as_ref().zip(bounds.ceiling.as_ref()) else {
            return;
        };
        let preparation = self.request.preparation.as_deref();
        let compared = shared_calculation(preparation.map(|p| &p.compared_recipe_cases), || {
            let quantified = env.ceiling_against(
                model,
                &self.opening,
                self.visits[0],
                self.shifts,
                self.seconds[0],
                true,
                None,
                Some(reference),
            );
            if quantified.rank != original.rank {
                return None;
            }
            quantified
                .recipe_cases
                .filter(|row| row.minimum_first_rates_by_pair.is_some())
        });
        if let Some(compared) = compared {
            if let Some(prep) = preparation {
                *prep.compared_recipe_diagnostics.borrow_mut() = Some(json!({
                    "minimumOpeningRatesPer10000": compared.minimum_opening_rates,
                    "minimumFirstRatesByPairPer10000": compared.minimum_first_rates_by_pair,
                    "minimumFinalRatesPer10000": compared.minimum_final_rates,
                }));
            }
            if let Some(unconditional) = bounds
                .ceiling
                .as_mut()
                .and_then(|root| root.recipe_cases.as_mut())
            {
                unconditional.minimum_opening_rates = compared.minimum_opening_rates;
                unconditional.minimum_first_rates_by_pair = compared.minimum_first_rates_by_pair;
                unconditional.improvement_pairs = compared.improvement_pairs;
                unconditional.minimum_final_rates = compared.minimum_final_rates;
                bounds.used_comparison_work = true;
            }
        }
    }
}

impl RootPreparation {
    fn record_recipes(&self, ceiling: Option<&Ceiling>) {
        if self.recipe_diagnostics.borrow().is_some() {
            return;
        }
        let Some(cases) = ceiling.and_then(|root| root.recipe_cases.as_ref()) else {
            return;
        };
        if let Some(rows) = &cases.final_by_opening {
            *self.recipe_diagnostics.borrow_mut() = Some(json!({
                "upperRanks": trajectory_ranks(rows),
                "minimumOpeningRatesPer10000": cases.minimum_opening_rates,
                "minimumFirstRatesByPairPer10000": cases.minimum_first_rates_by_pair,
                "minimumFinalRatesPer10000": cases.minimum_final_rates,
            }));
        }
    }
}

pub(super) fn trajectory_ranks(rows: &[Vec<Option<Rank>>]) -> Vec<Vec<Option<[String; 6]>>> {
    rows.iter()
        .map(|row| row.iter().map(|rank| rank.map(rank_value)).collect())
        .collect()
}

fn gold_diagnostics(opening_gold: Option<&GoldRequirement>) -> Value {
    json!(opening_gold.map(|req| json!({
        "paidTradeWorkScaledLowerAndUpper": req.paid_trade_work,
        "eligibleRoleCountsByStation": req.station_roles.as_ref().map(|items| items.values().map(BTreeSet::len).collect::<Vec<_>>()),
        "paidTradeWorkUnavailable": req.paid_trade_work_unavailable,
        "compatibleTradeFactoryFootprints": req.first_trade_factory_footprints.as_ref().map(Vec::len),
        "bothVisitsRequireGoldRecipes": true,
        "goldBatchesRequired": req.production.as_ref().map(|p| p.bars),
        "secondSharedWorkMakesOpeningImpossible": req.production_impossible,
        "firstRatePer10000": req.first_rate, "minimumHunters": req.min_hunters,
        "candidateHunters": req.hunters.len(), "huntControllerRequired": true,
        "firstPremiumTradeStations": req.first_premium.as_ref().map(|p| p.stations.len()),
        "firstNewPremiumsRequired": req.first_premium.as_ref().map(|p| p.first_new_required),
        "finalNewPremiumsRequired": req.first_premium.as_ref().and_then(|p| p.final_new_required),
        "freshBoundaryLockRequired": req.first_premium.as_ref().is_some_and(|p| p.requires_fresh_boundary_lock),
        "minimumManufacturingIdentitiesNeededByTrade": req.first_trade_factory_footprints.as_ref()
            .and_then(|rows| rows.iter().map(Vec::len).min()),
        "workersRequiredAtFactories": req.first_premium.as_ref().map(|p| p.busy_manufacturers.len()),
        "firstPremiumCannotKeepSecond": req.first_premium.as_ref().map(|p| p.cannot_keep_second.len())
    })))
}

fn record_trade(
    opening_gold_diagnostic: &mut Value,
    independent_opening_trade: Option<&OpeningPremium>,
    ceiling: Option<&Ceiling>,
) {
    if let Some(prem) = independent_opening_trade {
        if opening_gold_diagnostic.is_null() {
            *opening_gold_diagnostic = json!({"huntControllerRequired":false});
        }
        opening_gold_diagnostic["independentFirstNewPremiumsRequired"] =
            json!(prem.first_new_required);
        opening_gold_diagnostic["independentFirstPremiumTradeStations"] =
            json!(prem.stations.len());
        opening_gold_diagnostic["independentFinalNewPremiumsRequired"] =
            json!(prem.final_new_required);
        opening_gold_diagnostic["independentFreshBoundaryLockRequired"] =
            json!(prem.requires_fresh_boundary_lock);
    }
    if let Some(root) = ceiling {
        opening_gold_diagnostic["grossGoldUpper"] = json!(root.top.bars);
        opening_gold_diagnostic["grossGoldUpperUnderHardTargets"] =
            json!(root.qualified_gold_upper);
    }
}
