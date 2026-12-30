use crate::{
    Catalog, Entry, OperatorPool, Outcome, Stage,
    frames::{self, Battle, Input, Order},
    stage::MAX_TIME,
};
use anyhow::{Context, Result};
use dtnext_plan_stream::Budget;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct Trial<'a> {
    stage: Result<Stage>,
    input: Input,
    budget: Budget,
    terminal: &'a Value,
}

impl<'a> Trial<'a> {
    pub fn new(
        c: &Catalog,
        entry: &Entry,
        seed: i32,
        pool: Option<&OperatorPool>,
        terminal: &'a Value,
    ) -> Self {
        let budget = Budget::unlimited();
        let input = Input {
            identity: None,
            stage: entry.id.clone(),
            battle_seed: seed,
            context: Default::default(),
            orders: Vec::new(),
        };
        let stage = pool.context("archive_roster_unavailable").and_then(|pool| {
            Stage::load_with_roster(c, entry, &budget, None, Some(seed), &input.context, pool)
        });
        Self {
            stage,
            input,
            budget,
            terminal,
        }
    }

    fn queue_reports(
        &self,
        stage: &Stage,
        orders: &[Order],
        stamps: &[(f64, Option<u64>)],
    ) -> Value {
        use frames::{JournalLog, ReplayClock};
        let logs: Vec<_> = orders
            .iter()
            .zip(stamps)
            .map(|(order, &(seconds, signature))| JournalLog {
                order,
                seconds,
                signature,
            })
            .collect();
        let mut by_time = BTreeMap::<Vec<u32>, Vec<ReplayClock>>::new();
        let mut cases = Vec::new();
        for clock in [
            ReplayClock::Fixed,
            ReplayClock::Deterministic,
            ReplayClock::FloatAccumulator,
        ] {
            match clock.due(&logs) {
                Ok(due) => by_time.entry(due).or_default().push(clock),
                Err(e) => cases
                    .push(json!({"clocks":[clock],"status":"unavailable","reason":e.to_string()})),
            }
        }
        for (due, clocks) in by_time {
            let result = (|| -> Result<Value> {
                let run = frames::run_journal(stage, &logs, &due, &self.budget)?;
                let input = Input {
                    orders: run.effective,
                    ..self.input.clone()
                };
                let effective = Battle::new(stage, &input.orders, false)?.finish(&self.budget)?;
                let reproduced =
                    effective.outcome == run.outcome && effective.assessment == run.assessment;
                let applied_all = orders.len() == input.orders.len();
                let comparable = run.outcome.end.terminal() && reproduced && applied_all;
                Ok(json!({"clocks":clocks,
                    "status":if comparable {"completed"} else {"incomplete"},
                    "applied_all":applied_all, "attempts":run.attempts,
                    "pending":run.pending, "unread":run.unread,
                    "input":input,"input_hash":effective.input_hash,"local_reproduced":reproduced,
                    "outcome":run.outcome, "assessment":run.assessment,
                    "terminal_comparison":comparable.then(|| counters(self.terminal,&run.outcome)),
                    "client_verified":false
                }))
            })();
            cases.push(result.unwrap_or_else(
                |e| json!({"clocks":clocks,"status":"unavailable","reason":format!("{e:#}")}),
            ));
        }
        json!(cases)
    }

    pub fn run(&self, orders: Vec<Order>, stamps: &[(f64, Option<u64>)]) -> Value {
        let input = Input {
            orders,
            ..self.input.clone()
        };
        let mut report = match &self.stage {
            Ok(stage) => {
                let mut report = evaluate(stage, &input.orders, self.terminal, &self.budget);
                report["identity"] = json!(stage.identity);
                report["queue_candidates"] = self.queue_reports(stage, &input.orders, stamps);
                if report["input_hash"].is_null() {
                    report["input_hash"] = json!(frames::hash(&stage.identity, &input.orders).ok());
                }
                report
            }
            Err(e) => json!({"status":"unavailable","reason":format!("{e:#}")}),
        };
        report["input"] = json!(input);
        report["client_verified"] = Value::Bool(false);
        report
    }
}

fn counters(raw: &Value, outcome: &Outcome) -> Value {
    let mut fields = json!({});
    let mut complete = true;
    let mut equal = true;
    for (key, local) in [
        ("kills", outcome.kills as i64),
        ("lives", i64::from(outcome.lives)),
        ("leaked", outcome.leaked as i64),
        ("dp", i64::from(outcome.dp)),
    ] {
        let archive = raw[key].as_i64();
        let delta = archive.and_then(|n| local.checked_sub(n));
        complete &= delta.is_some();
        equal &= delta == Some(0);
        fields[key] = json!({"archive":archive,"local":local,"delta":delta});
    }
    let candidate = raw["candidate_duration_ticks"].as_i64();
    let local_tick = i64::from(outcome.tick);
    let frames = i64::from(outcome.events);
    let valid = raw["valid_kills"].as_i64();
    fields["required_kills_hypothesis"] = json!({
        "archive_valid_kills":valid,"local_required_kills":outcome.required_kills,
        "delta":valid.and_then(|n|(outcome.required_kills as i64).checked_sub(n)),
        "scope":"按 NotCountInTotal 排除的计数与录像 validKilledEnemiesCnt 的关系待验证，不纳入 same_counters"
    });
    fields["same_counters"] = json!(complete.then_some(equal));
    fields["duration"] = json!({
        "standard_play_time":raw["standard_play_time"],"candidate_duration_ticks":candidate,
        "local_last_tick":local_tick,"local_frames":frames,
        "last_tick_minus_duration":candidate.map(|n|local_tick-n),
        "frames_minus_duration":candidate.map(|n|frames-n)
    });
    fields
}

fn rejected(orders: &[Order], index: usize, reason: &anyhow::Error) -> Value {
    let Some(order) = orders.get(index) else {
        return Value::Null;
    };
    let tick = order.tick();
    let first = orders.partition_point(|o| o.tick() < tick);
    json!({"index":index,"tick":tick,"order_in_tick":index-first,"order":order,
        "reason":reason.root_cause().to_string(),"remaining":orders.len()-index})
}

fn evaluate(stage: &Stage, orders: &[Order], terminal: &Value, budget: &Budget) -> Value {
    let mut battle = match Battle::new(stage, orders, false) {
        Ok(battle) => battle,
        Err(e) => {
            let limit = stage.rules.timeout.min(MAX_TIME);
            let invalid = orders.iter().position(|o| o.tick() > limit);
            return json!({"status":if invalid.is_some() {"invalid_order"} else {"unavailable"},
                "reason":format!("{e:#}"),"applied_orders":0,
                "failed_order":invalid.map(|i|rejected(orders,i,&e))});
        }
    };
    match battle.finish(budget) {
        Ok(sim) => {
            let completed = sim.outcome.end.terminal();
            json!({"status":if completed {"completed"} else {"incomplete"},
                "applied_orders":battle.applied_orders(),"input_hash":sim.input_hash,
                "outcome":sim.outcome,"assessment":sim.assessment,
                "terminal_comparison":completed.then(|| counters(terminal,&sim.outcome))})
        }
        Err(e) => {
            let applied = battle.applied_orders();
            let after_end = e
                .root_cause()
                .to_string()
                .starts_with("unplayed_action_after_tick_");
            let next_tick = battle.tick().map_or(0, |t| t + 1);
            let invalid = after_end || orders.get(applied).is_some_and(|o| o.tick() == next_tick);
            let status = if after_end {
                "order_after_end"
            } else if invalid {
                "invalid_order"
            } else {
                "simulation_error"
            };
            json!({"status":status,"reason":format!("{e:#}"),"applied_orders":applied,
                "last_completed_tick":battle.tick(),"failed_order":invalid.then(||rejected(orders,applied,&e)),
                "assessment":battle.assessment(),"assessment_scope":"interrupted"})
        }
    }
}
