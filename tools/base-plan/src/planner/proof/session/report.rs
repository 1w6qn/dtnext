use super::*;

struct Checkpoint {
    exhausted: bool,
    complete: bool,
    cell_complete: bool,
    next_unresolved: Option<Vec<usize>>,
    frontier: Option<Frontier>,
}

struct ProofRanks {
    lower_rank: Option<Rank>,
    upper_rank: Option<Rank>,
    cell_upper_rank: Option<Rank>,
    certificate: Option<Value>,
}

impl ProofPlan<'_> {
    pub(super) fn finish(
        mut self,
        model: &mut Model<'_>,
        mut outcome: SearchOutcome,
    ) -> Result<(search::SearchResult, Proof)> {
        let checkpoint = self.checkpoint(model, &mut outcome)?;
        // 补解只参与最终择优，证书和上下界取自补解前的搜索。
        let ranks = self.proof_ranks(model, &outcome, &checkpoint);
        let scoped = self.scoped();
        let resume = self.resumed();
        let checking = self.checking();
        let complete = checkpoint.complete;
        let mut best = outcome.incumbent.best.take();
        let evaluated = outcome.stats.evaluated;
        let mut total = evaluated.saturating_add(
            outcome
                .witness
                .seed_seat_stats
                .as_ref()
                .map_or(0, |s| s.evaluated),
        );
        let mut source = "enumeration";
        let mut fallback = None;
        let warm = outcome.warmup.beam.take();
        if !complete && !scoped && !self.request.unpruned && !resume && self.deadline.is_none() {
            let result = warm.unwrap_or_else(|| {
                search::run(
                    model,
                    self.opening,
                    self.shifts,
                    self.shifts.last().unwrap().end,
                    self.budget,
                )
            });
            match result {
                Ok(beam) => {
                    total += beam.evaluated;
                    let rank = model.rank(&beam.best, true);
                    fallback = Some(json!({"evaluated":beam.evaluated, "objective":rank.0}));
                    if best.as_ref().is_none_or(|n| rank > model.rank(n, true)) {
                        source = "beam";
                        best = Some(beam.best);
                    }
                }
                Err(err) if best.is_none() => bail!(
                    "proof budget exhausted after {evaluated} evaluations without a feasible witness; feasibility unknown; fallback: {err:#}"
                ),
                Err(err) => fallback = Some(json!({"error":format!("{err:#}")})),
            }
        } else if let Some(Ok(seed)) = warm {
            total += seed.evaluated;
        }
        let Some(best) = best else {
            return Err(outcome.no_witness(self.request, self.order, checkpoint, resume));
        };
        let ProofRanks {
            lower_rank,
            upper_rank,
            cell_upper_rank,
            certificate,
        } = ranks;
        let SearchOutcome {
            bounds,
            incumbent,
            witness,
            warmup,
            stats,
            exploration,
        } = outcome;
        let ceiling = &bounds.ceiling;
        let envelope = &bounds.envelope;
        let limit = self.request.limit;
        let bound = lower_rank.map(|r| r.0);
        let relaxed = ceiling.as_ref().map(|n| n.rank.0);
        let upper = upper_rank.map(|rank| rank.0);
        ensure!(
            lower_rank
                .zip(ceiling.as_ref().map(|root| root.rank))
                .is_none_or(|(lo, hi)| lo <= hi),
            "proof rank bound contradicted by a feasible schedule"
        );
        let long_orders_report = bounds.long_orders_report();
        let mut report = json!({
            "scope":"fixed_layout_joint_staffing_and_configured_production",
            "actionOrder":"mandatory_orundum_then_production_then_staff_by_slot",
            "endOperations":"configured_policy",
            "complete":complete,
            "termination": checkpoint.termination(&stats, exploration.cutoff, resume),
            "evaluationLimit":(limit != 0).then_some(limit),
            "evaluated":evaluated, "selected":source, "fallback":fallback,
            "eligibleStaff":self.pool.len()-1, "staffRooms":self.room_ids, "seats":self.seat_count,
            "experienceCreditQuantum":envelope.as_ref().map_or_else(|| model.experience_quantum(), |bound| bound.experience_quantum(model)),
            "evaluationsByPeriod":stats.per_shift, "rejected":stats.rejected, "merged":stats.merged,
            "visitedLeaves":incumbent.leaves, "feasibleLeaves":incumbent.feasible,
            "firstWitnessEvaluations":warmup.first_witness_evaluations,
            "guidedEvaluations":warmup.guided,"speedProjections":warmup.projections,"prunedSubtrees":stats.pruned,
            "capacityRelaxation":ceiling.as_ref().map(|n| n.capacity.clone().unwrap_or_else(||json!({"objective":relaxed,"lmd":n.top.lmd,"exp":n.top.exp,"goldBars":n.top.bars}))),
            "workRelaxation": bounds.work_report(self.seconds[0], relaxed, long_orders_report),
            "lowerBound":bound, "upperBound":upper,
            "objectiveGap":upper.zip(bound).map(|(hi,lo)| hi-lo),
        });
        bounds.write_recipes(&mut report);
        report["certificate"] = json!(certificate);
        report["explorationFrontier"] = json!(checkpoint.frontier);
        if let Some((radices, scope)) = exploration.cell_radices.zip(self.request.root_cell) {
            // 只有在当前单元找到更优解，才可把证书计作局部下界。
            let scoped_reference = witness.scoped_reference;
            let reference_only = scoped_reference.is_some() && lower_rank == scoped_reference;
            report["rootCell"] = json!({
                "version": self.order, "binding": self.request.binding, "prefix": scope.prefix, "nextDigit": scope.next_digit, "tail": scope.tail,
                "radices": radices, "tailRadices": exploration.tail_radices, "nextUnresolved": checkpoint.next_unresolved,
                "complete": checkpoint.cell_complete, "upperRank": cell_upper_rank.map(rank_value),
                "referenceOnly": reference_only, "referenceRank": scoped_reference.map(rank_value),
                "scopeRecipeUpperRank": exploration.scope_recipe_ceiling.flatten().map(rank_value),
                "localLowerRank": (!reference_only).then_some(lower_rank).flatten().map(rank_value)
            });
        }
        report["resumedExploration"] = json!(resume);
        stats.write_prunes(&mut report);
        report["replayedWitnessAlternatives"] = json!(warmup.deletion_trials);
        report["certificateVerified"] = json!(checking && complete);
        report["initialWitnessReplayed"] = json!(self.request.seed.is_some() && !checking);
        report["reusedScopedReferenceReplay"] = json!(witness.shared_seed_replay);
        report["policyCandidateReplayed"] = json!(self.request.candidate.is_some());
        if let Some(s) = witness.seed_seat_stats {
            report["seedSeatRefinement"] = json!({
                "evaluated": s.evaluated,
                "terminalAlternativesEvaluated": s.terminal_alternatives_evaluated,
                "improvedSeats": s.improved_seats,
                "allRequestedSeatsChecked": s.all_requested_seats_checked,
                "isGlobalProof": false
            });
        }
        report["usesRelaxations"] = json!(envelope.is_some());
        report["comparisonProductionWork"] = json!(bounds.used_comparison_work);
        report["lowerRank"] = json!(lower_rank.map(rank_value));
        report["upperRank"] = json!(upper_rank.map(rank_value));
        report["primaryObjectiveProven"] =
            json!(!scoped && bound.zip(upper).is_some_and(|(lo, hi)| lo == hi));
        report["rootUpperRank"] = json!(ceiling.as_ref().map(|root| rank_value(root.rank)));
        report["zeroActionSplit"] = json!(warmup.zero_action_split);
        report["timeLimitMs"] = json!(self.request.time_limit_ms);
        report["openingGoldRequirement"] = bounds.opening_gold_diagnostic;
        report["proofElapsedMs"] = json!(self.started.elapsed().as_millis() as u64);
        if let Some(bounds) = envelope {
            report["workUnavailableReason"] = json!(bounds.work_unavailable);
        }
        Ok((
            search::SearchResult {
                baseline: self.baseline,
                best,
                evaluated: total,
            },
            Proof { complete, report },
        ))
    }

    fn checkpoint(
        &mut self,
        model: &mut Model<'_>,
        outcome: &mut SearchOutcome,
    ) -> Result<Checkpoint> {
        let scoped = self.scoped();
        let exhausted = outcome.exploration.stack.is_empty();
        let complete = exhausted && !self.resumed() && !scoped;
        let cell_complete = scoped && exhausted;
        if cell_complete && self.tail().is_some() && outcome.exploration.tail_radices.is_none() {
            self.complete_tail(model, outcome)?;
        }
        let stack = &outcome.exploration.stack;
        // 子帧尚未完成时必须保留进入它的根游标。
        let next_unresolved = if !scoped || exhausted {
            None
        } else if self.tail().is_some() {
            stack.get(1).filter(|f| !f.done).map(|f| f.digits.clone())
        } else if stack.len() > 1 {
            outcome.exploration.active_root_digits.take()
        } else {
            stack.first().filter(|f| !f.done).map(|f| f.digits.clone())
        };
        let frontier = stack.last().filter(|_| !scoped).map(|last| Frontier {
            version: self.order,
            binding: self.request.binding.clone(),
            unpruned: self.request.unpruned,
            path: last.node.witness.choices().into_iter().cloned().collect(),
            cursors: stack
                .iter()
                .map(|f| Cursor {
                    digits: f.digits.clone(),
                    done: f.done,
                })
                .collect(),
        });
        if let Some(journal) = self.journal.as_mut() {
            // 无可行证书时也需要保留进度，先落盘再判定结果。
            if let Some(progress) = frontier.as_ref() {
                journal.append_pending(progress)?;
            } else if exhausted {
                journal.append_exhausted(&self.request.binding, self.request.unpruned)?;
            }
        }
        let cutoff = outcome.exploration.cutoff;
        let evaluated = outcome.stats.evaluated;
        ensure!(
            !self.checking() || complete,
            "witness replayed, but optimality verification hit the {cutoff} limit after {evaluated} transitions"
        );
        Ok(Checkpoint {
            exhausted,
            complete,
            cell_complete,
            next_unresolved,
            frontier,
        })
    }

    fn complete_tail(&mut self, model: &mut Model<'_>, outcome: &mut SearchOutcome) -> Result<()> {
        let stats = &mut outcome.stats;
        let exploration = &mut outcome.exploration;
        if self.request.limit != 0 && stats.evaluated >= self.request.limit {
            return Err(UnfinishedCell {
                version: self.order,
                binding: std::mem::take(&mut self.request.binding),
                scope: self.request.root_cell.take().expect("scoped frame"),
                radices: exploration
                    .cell_radices
                    .take()
                    .expect("scoped frame has radices"),
                tail_radices: exploration.tail_radices.take(),
                evaluated: stats.evaluated,
                first_boundary: std::mem::take(&mut stats.first_boundary),
                cutoff: "budget",
                next_unresolved: None,
                prunes: std::mem::take(&mut stats.prunes),
            }
            .into());
        }
        exploration.tail_radices = Some(self.validate_terminal_shape(
            model,
            &self.opening,
            self.request.root_cell.as_ref().expect("scoped frame"),
        )?);
        stats.evaluated = stats.evaluated.saturating_add(1);
        stats.per_shift[0] = stats.per_shift[0].saturating_add(1);
        Ok(())
    }

    fn proof_ranks(
        &self,
        model: &Model<'_>,
        outcome: &SearchOutcome,
        checkpoint: &Checkpoint,
    ) -> ProofRanks {
        let best = outcome.incumbent.best.as_ref();
        let lower_rank = best.map(|n| model.rank(n, true));
        let certificate = best.map(|n| n.certificate(model, &self.request.binding));
        let ceiling = &outcome.bounds.ceiling;
        let exploration = &outcome.exploration;
        let upper_rank = if self.resumed() {
            // Imported cursors can order exploration, never certify skipped work.
            ceiling
                .as_ref()
                .map(|top| lower_rank.map_or(top.rank, |lo| lo.max(top.rank)))
        } else if checkpoint.complete || checkpoint.cell_complete {
            lower_rank
        } else {
            // Include the decision intercepted by the limit, even if it was last
            // in its frame. Closed ancestors need no further work.
            exploration
                .budget_ceiling
                .and_then(|start| {
                    exploration
                        .stack
                        .iter()
                        .filter(|f| !f.done)
                        .try_fold(start, |top, f| Some(top.max(f.remaining_ceiling()?)))
                })
                .map(|upper| lower_rank.map_or(upper, |lower| upper.max(lower)))
        };
        let cell_upper_rank = upper_rank.map(|rank| {
            exploration
                .scope_recipe_ceiling
                .flatten()
                .map_or(rank, |bound| {
                    rank.min(lower_rank.map_or(bound, |lo| lo.max(bound)))
                })
        });
        let upper_rank = if self.scoped() {
            ceiling
                .as_ref()
                .map(|top| lower_rank.map_or(top.rank, |lo| top.rank.max(lo)))
        } else {
            upper_rank
        };
        ProofRanks {
            lower_rank,
            upper_rank,
            cell_upper_rank,
            certificate,
        }
    }
}

impl Checkpoint {
    fn termination(&self, stats: &Evaluations, cutoff: &'static str, resume: bool) -> &'static str {
        if self.cell_complete {
            "cell_exhausted"
        } else if resume && self.exhausted {
            "resumed_unverified"
        } else if !self.complete {
            cutoff
        } else if stats.pruned
            + stats.recipe_pruned
            + stats.opening_staff_pruned
            + stats.opening_cohort_pruned
            + stats.production_cohort_pruned
            != 0
        {
            "bounded"
        } else {
            "exhausted"
        }
    }
}

impl SearchOutcome {
    fn no_witness(
        self,
        request: Request,
        order: u32,
        checkpoint: Checkpoint,
        resume: bool,
    ) -> anyhow::Error {
        let Request {
            binding, root_cell, ..
        } = request;
        let Exploration {
            cell_radices,
            tail_radices,
            cutoff,
            ..
        } = self.exploration;
        let Evaluations {
            evaluated,
            first_boundary,
            prunes,
            ..
        } = self.stats;
        let Checkpoint {
            cell_complete,
            complete,
            exhausted,
            next_unresolved,
            ..
        } = checkpoint;
        if cell_complete {
            return EmptyCell {
                version: order,
                binding,
                scope: root_cell.expect("scoped frame"),
                radices: cell_radices.expect("scoped frame has radices"),
                tail_radices,
                evaluated,
                first_boundary,
                prunes,
            }
            .into();
        }
        if root_cell.is_some() {
            return UnfinishedCell {
                version: order,
                binding,
                scope: root_cell.expect("scoped frame"),
                radices: cell_radices.expect("scoped frame has radices"),
                tail_radices,
                evaluated,
                first_boundary,
                cutoff,
                next_unresolved,
                prunes,
            }
            .into();
        }
        if resume && exhausted {
            return anyhow::anyhow!(
                "resumed exploration exhausted its cursor after {evaluated} evaluations without a feasible witness; feasibility unknown"
            );
        }
        if !complete {
            return anyhow::anyhow!(
                "proof stopped at the {cutoff} limit after {evaluated} evaluations without a feasible witness; feasibility unknown{}",
                if prunes.gold_role == 0 { String::new() } else {
                    format!(" ({} opening prefixes excluded by the Gold requirement)", prunes.gold_role)
                }
            );
        }
        anyhow::anyhow!(
            "no feasible joint schedule in the configured decision space after {evaluated} evaluations"
        )
    }
}

impl Evaluations {
    fn write_prunes(&self, report: &mut Value) {
        report["prunedOpeningRecipes"] = json!(self.recipe_pruned);
        report["prunedRecipePrefixes"] = json!(self.recipe_prefix_pruned);
        report["prunedOpeningFactoryTeams"] = json!(self.opening_staff_pruned);
        report["prunedOpeningFactoryPrefixes"] = json!(self.opening_cohort_pruned);
        report["prunedPartialFactoryPrefixes"] = json!(self.partial_factory_pruned);
        report["prunedProductionPrefixes"] = json!(self.production_cohort_pruned);
        report["firstTurnBoundary"] = json!(self.first_boundary);
        self.prunes.write(report);
    }
}

impl RootBounds {
    fn long_orders_report(&self) -> Option<Value> {
        let env = self.envelope.as_ref()?;
        let bound = env.long_orders.as_ref()?;
        Some(json!({
            "holder": bound.holder,
            "maxOrders": bound.max_orders,
            "ratesPer10000": bound.rates,
            "importedClocks": bound.imported_clocks,
            "fullOrdersByPeriod": bound.full_orders,
            "deferredLegacyStationFullPremiumUpper": bound.legacy_premium_terminal_cap.as_ref().map(|(_, upper, _)| upper),
            "legacyPremiumModeMask": bound.legacy_premium_terminal_cap.as_ref().map(|(_, _, modes)| modes),
            "roleFreeRootPremiumUpper": env.role_free_root_premium_upper.get(),
            "firstMintCandidates": bound.first_mint_candidates,
            "firstVisitMintCapsAtUncoupledPremiumLimit": bound.first_joint_mint_caps,
            "firstVisitCrewPremiumLimit": bound.first_crew_premium_cap,
            "firstVisitSynchronizedMintCount": bound.first_synchronized_ids
        }))
    }

    fn work_report(
        &self,
        seconds: i64,
        relaxed: Option<i128>,
        long_orders_report: Option<Value>,
    ) -> Option<Value> {
        let n = self.ceiling.as_ref()?;
        n.capacity.as_ref()?;
        let speed = &self.work()?.speed;
        let mut report = json!({
            "objective": relaxed, "lmd": n.top.lmd, "exp": n.top.exp, "goldBars": n.top.bars,
            "stationFrontier": n.station_frontier,
            "lmdUpperByExperience": n.cash_bands,
            "jointProductWorkPairs": n.product_frontier_size,
            "recipePatternCount": n.recipe_cases.as_ref().map(|x| x.patterns),
            "openingRecipeUpperRanks": n.recipe_cases.as_ref().map(|x| x.ranks.iter().map(|r| r.map(rank_value)).collect::<Vec<_>>()),
            "longOrders": long_orders_report,
            "seconds": seconds, "totalRatePer10000": speed.total_rate,
            "goldRatesPer10000": speed.gold_rates,
            "singleRatePer10000": speed.single_rate,
            "retainedRooms": speed.retained_rooms,
            "occupancyBoundSources": speed.occupancy_bound_sources
        });
        report["goldBarsUnderHardTargets"] = json!(n.qualified_gold_upper);
        Some(report)
    }

    fn write_recipes(&self, report: &mut Value) {
        if let Some(cases) = self.recipes() {
            report["workRelaxation"]["mixedStaffTightenedRecipePatterns"] =
                json!(cases.mixed_staff_tightened_patterns);
            report["workRelaxation"]["openingStaffFloorCuts"] =
                json!(cases.opening_staff_floor_cuts);
            report["workRelaxation"]["replayedRecipeHistoryMasks"] =
                json!(cases.replayed_recipe_history_masks);
            if let Some(matrix) = &cases.final_by_opening {
                report["workRelaxation"]["recipeTrajectoryUpperRanks"] =
                    json!(opening::trajectory_ranks(matrix));
            }
        }
    }
}
