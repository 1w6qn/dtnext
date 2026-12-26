use super::{
    Action, Scenario, Solve, batch, budget, explain, get_obs, inspect, load_plan, micros, output,
    practice, print, session, solve, stream, workshop,
};
use crate::{Catalog, DISCLAIMER, MODEL, Observation, Plan, Stage, variants};
use anyhow::{Context, Result, ensure};
use dtnext_plan_stream::Budget;
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

impl Action {
    pub(super) fn execute(
        self,
        catalog: Catalog,
        catalog_us: u64,
        roster: Option<&Path>,
    ) -> Result<()> {
        match self {
            Self::Catalog { prefix, operators } => print(&catalog_report(
                &catalog,
                prefix.as_deref(),
                operators,
                catalog_us,
            )),
            Self::Variants { stage } => print(&variant_report(&catalog, &stage)?),
            Self::Robust {
                stage,
                limits,
                rounds,
                budget_ms,
                out,
            } => {
                let budget = budget(Instant::now(), budget_ms)?;
                let report = variants::robust(&catalog, &stage, limits, rounds, &budget)?;
                output::report(&report, out.as_deref())
            }
            Self::Inspect(scenario) => print(&scenario.inspect(&catalog)?),
            Self::Solve(config) => config.execute(&catalog, catalog_us),
            Self::Adjust(edit) => print(&edit.apply(&catalog)?),
            Self::Verify {
                plan,
                all_variants: true,
                ..
            } => verify_all(&catalog, &plan.read(&catalog)?),
            Self::Verify { plan, practice, .. } => {
                let plan = plan.read(&catalog)?;
                print(&verify(&catalog, &plan, practice, roster)?)
            }
            Self::Show { plan } => output::sheet(&catalog, &plan.read(&catalog)?),
            Self::Margin { plan, frames } => {
                let plan = plan.read(&catalog)?;
                let budget = Budget::unlimited();
                let stage = catalog.plan_stage(&plan, &budget)?;
                print(&crate::margin(&stage, &plan, frames, &budget)?)
            }
            Self::Checkpoint { plan, tick, out } => {
                let plan = plan.read(&catalog)?;
                let budget = Budget::unlimited();
                let stage = catalog.plan_stage(&plan, &budget)?;
                let observation = plan.checkpoint(&stage, tick, &budget)?;
                output::report(&observation, out.as_deref())
            }
            Self::Stream {
                stage,
                variant,
                limits,
            } => {
                let budget = Budget::unlimited();
                let prepared = catalog
                    .stage(&stage)
                    .and_then(|entry| catalog.prepare(entry, variant, &budget))
                    .map_err(explain)?;
                drop(catalog);
                stream(prepared, limits)
            }
            Self::Polish(config) => {
                let summary =
                    output::with_catalog_time(batch::polish(&catalog, config)?, catalog_us);
                print(&summary)?;
                ensure!(
                    summary["errors"].as_array().is_some_and(Vec::is_empty),
                    "部分方案复验或写出失败，详见 errors"
                );
                Ok(())
            }
            Self::Sweep(config) => {
                let summary = batch::execute(&catalog, config)?;
                print(&output::with_catalog_time(summary, catalog_us))
            }
        }
    }
}

fn catalog_report(
    catalog: &Catalog,
    prefix: Option<&str>,
    operators: bool,
    catalog_us: u64,
) -> Value {
    let roster = catalog.roster();
    let mut report = json!({
        "model": MODEL,
        "scope": DISCLAIMER,
        "catalog_us": catalog_us,
        "release": catalog.release,
        "version": catalog.version,
        "package": catalog.package_hash(),
        "coverage": catalog.inventory,
        "roster_hash": roster.hash,
        "max_base": roster.max_base,
        "maxed": roster.maxed,
    });
    if let Some(prefix) = prefix {
        report["stages"] = json!(
            catalog
                .entries
                .values()
                .filter(|entry| entry.id.starts_with(prefix))
                .collect::<Vec<_>>()
        );
    }
    if operators {
        report["operators"] = json!(roster.ops);
        report["omitted"] = json!(roster.omitted);
    }
    report
}

fn variant_report(catalog: &Catalog, stage: &str) -> Result<Value> {
    let (identity, deck) = catalog.variants(stage, &Budget::unlimited())?;
    Ok(json!({
        "identity": identity,
        "scope": DISCLAIMER,
        "client_verified": false,
        "assumption": variants::ASSUMPTION,
        "max_exhaustive_cases": variants::MAX_CASES,
        "deck": deck,
    }))
}

impl Scenario {
    fn inspect(&self, catalog: &Catalog) -> Result<Value> {
        let entry = catalog.stage(&self.stage)?;
        let stage = Stage::load_variant(catalog, entry, &Budget::unlimited(), self.variant)
            .map_err(explain)?;
        inspect(&stage, &get_obs(self.observation.as_deref())?)
    }

    fn matches(&self, catalog: &Catalog, plan: &Plan) -> Result<bool> {
        Ok(plan.identity.stage == catalog.stage(&self.stage)?.id
            && plan.identity.variant == self.variant)
    }
}

impl Solve {
    fn observation(&self, catalog: &Catalog, prior: Option<&Plan>) -> Result<Observation> {
        if let Some(plan) = prior {
            ensure!(
                self.scenario.matches(catalog, plan)?,
                "继续搜索时关卡或分支不符"
            );
            catalog.verify(plan, &Budget::unlimited())?;
            return Ok(plan.observation.clone());
        }
        if let (Some(path), Some(tick)) = (self.lock_plan.as_deref(), self.lock_through) {
            let plan = load_plan(path)?;
            ensure!(
                self.scenario.matches(catalog, &plan)?,
                "锁定开局与当前关卡或分支不符"
            );
            let budget = Budget::unlimited();
            let stage = catalog.plan_stage(&plan, &budget)?;
            return plan.checkpoint(&stage, tick, &budget);
        }
        get_obs(self.scenario.observation.as_deref())
    }

    fn execute(self, catalog: &Catalog, catalog_us: u64) -> Result<()> {
        let prior = self.resume_plan.as_deref().map(load_plan).transpose()?;
        let observation = self.observation(catalog, prior.as_ref())?;
        let mut solved = solve(
            catalog,
            catalog.stage(&self.scenario.stage)?,
            self.scenario.variant,
            self.limits,
            self.budget_ms,
            session::Input {
                observation,
                prior,
                first_clear: self.first_clear,
                pause: self.pause_file,
            },
            self.compact,
        )?;
        if self.review
            && let Some(plan) = &solved.plan
        {
            let stage = catalog.plan_stage(plan, &Budget::unlimited())?;
            workshop::review(&stage, &mut solved)?;
        }
        output::solution(catalog, solved, self.out.as_deref(), self.sheet, catalog_us)
    }
}

fn verify_all(catalog: &Catalog, plan: &Plan) -> Result<()> {
    let certificate = variants::verify_all(catalog, plan, &Budget::unlimited())?;
    print(&json!({
        "scope": DISCLAIMER,
        "client_verified": false,
        "verified": certificate.all_model_perfect,
        "identity": plan.identity,
        "certificate": certificate,
    }))?;
    ensure!(certificate.all_model_perfect, "not_all_variants_perfect");
    Ok(())
}

fn verify(catalog: &Catalog, plan: &Plan, practice: bool, roster: Option<&Path>) -> Result<Value> {
    let budget = Budget::unlimited();
    let stage = catalog.verify(plan, &budget)?;
    let mut result = json!({
        "verified": true,
        "client_verified": false,
        "scope": DISCLAIMER,
        "identity": plan.identity,
        "warnings": stage.warnings,
        "actions": plan.actions.len(),
        "skills": plan.skills.len(),
        "outcome": plan.outcome,
        "fingerprint": plan.fingerprint,
        "replay_us": micros(budget.elapsed()),
    });
    if practice {
        result["practice"] = practice::seal(
            catalog,
            &stage,
            plan,
            roster.context("演习需指定所选存档的 --roster 快照")?,
        )?;
    }
    Ok(result)
}
