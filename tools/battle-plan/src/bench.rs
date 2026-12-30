use crate::{
    Catalog, Outcome, Plan, Stage,
    frames::{Battle, Input, Order},
};
use anyhow::{Context, Result, ensure};
use dtnext_plan_stream::Budget;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

struct Group {
    stage: Stage,
    members: Vec<usize>,
}

impl Group {
    fn checkpoint<'a>(
        &'a self,
        inputs: &'a [Input],
        plans: &[Plan],
        budget: &Budget,
    ) -> Result<Option<Battle<'a>>> {
        let first = self.members[0];
        let orders = &inputs[first].orders;
        // 同帧可能有多步操作，分歧帧必须整帧重算。完全相同的计划只缓存前半程。
        let split = self
            .members
            .iter()
            .skip(1)
            .filter_map(|&index| {
                let other = &inputs[index].orders;
                let common = orders.iter().zip(other).take_while(|(a, b)| a == b).count();
                orders
                    .get(common)
                    .into_iter()
                    .chain(other.get(common))
                    .map(Order::tick)
                    .min()
            })
            .min()
            .unwrap_or_else(|| plans[first].outcome.tick.div_ceil(2));
        let Some(tick) = split.checked_sub(1) else {
            return Ok(None);
        };
        let mut prefix = Battle::new(&self.stage, orders, false)?;
        ensure!(
            prefix.advance_to(tick, budget)?.is_none(),
            "共用前缀已到终局"
        );
        for &i in &self.members {
            prefix
                .branch(&inputs[i].orders)
                .with_context(|| format!("输入 {} 的前缀不一致", i + 1))?;
        }
        Ok(Some(prefix))
    }
}

struct Case<'a> {
    index: usize,
    stage: &'a Stage,
    plan: &'a Plan,
    orders: &'a [Order],
    checkpoint: Option<&'a Battle<'a>>,
}

impl Case<'_> {
    fn evaluate(&self, reuse: bool, budget: &Budget) -> Result<Outcome> {
        let mut battle = match self.checkpoint.filter(|_| reuse) {
            Some(prefix) => prefix.branch(self.orders)?,
            None => Battle::new(self.stage, self.orders, false)?,
        };
        Ok(battle.finish(budget)?.outcome)
    }
}

#[derive(Default)]
struct Batch {
    times: Vec<Duration>,
    errors: usize,
    differences: Vec<(usize, Value)>,
}

fn micros(d: Duration) -> f64 {
    d.as_secs_f64() * 1_000_000.
}

fn run(
    cases: &[Case<'_>],
    total: usize,
    workers: usize,
    reuse: bool,
    setup: Duration,
    budget: &Budget,
) -> Result<Value> {
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut batch = Batch::default();
        while !budget.should_stop() {
            let task = next.fetch_add(1, Ordering::Relaxed);
            if task >= total {
                break;
            }
            let case = &cases[task % cases.len()];
            let start = Instant::now();
            let result = case.evaluate(reuse, budget);
            let elapsed = start.elapsed();
            let difference = match result {
                Ok(outcome) => {
                    batch.times.push(elapsed);
                    if outcome == case.plan.outcome {
                        continue;
                    }
                    json!({"actual":outcome})
                }
                Err(_) if budget.should_stop() => break,
                Err(error) => {
                    batch.errors += 1;
                    json!({"error":format!("{error:#}")})
                }
            };
            batch.differences.push((task, difference));
        }
        batch
    };
    let start = Instant::now();
    let batches = if workers == 1 {
        vec![worker()]
    } else {
        thread::scope(|scope| -> Result<Vec<Batch>> {
            let mut handles = Vec::new();
            for _ in 0..workers {
                handles.push(thread::Builder::new().spawn_scoped(scope, &worker)?);
            }
            handles
                .into_iter()
                .map(|h| h.join().map_err(|_| anyhow::anyhow!("性能核对线程异常")))
                .collect()
        })?
    };
    let wall = start.elapsed();
    let mut times = Vec::new();
    let mut failures = Vec::new();
    let mut errors = 0;
    for batch in batches {
        times.extend(batch.times);
        failures.extend(batch.differences);
        errors += batch.errors;
    }
    let mut differences = BTreeMap::new();
    failures.sort_unstable_by_key(|(task, _)| *task);
    for (task, detail) in failures {
        let case = &cases[task % cases.len()];
        differences.entry(case.index).or_insert_with(|| {
            let mut issue = detail;
            issue["input"] = json!(case.index + 1);
            issue["first_repeat"] = json!(task / cases.len() + 1);
            issue["fingerprint"] = json!(case.plan.fingerprint);
            issue["expected"] = json!(case.plan.outcome);
            issue
        });
    }
    times.sort_unstable();
    let completed = times.len();
    let latency = (!times.is_empty()).then(|| {
        let mean = micros(times.iter().sum()) / completed as f64;
        let percentile = |p: usize| micros(times[(p * completed).div_ceil(100) - 1]);
        json!({"mean":mean,"p50":percentile(50),"p95":percentile(95),"max":percentile(100)})
    });
    let throughput =
        |t: Duration| (completed > 0 && !t.is_zero()).then(|| completed as f64 / t.as_secs_f64());
    let finished = completed + errors == total;
    Ok(
        json!({"workers":workers,"completed":completed,"errors":errors,"finished":finished,
        "elapsed_us":micros(wall),"prefix_setup_us":micros(setup),"battle_us":latency,
        "candidates_per_second":throughput(wall),"including_setup_per_second":throughput(wall + setup),
        "consistent":finished.then_some(differences.is_empty()),
        "differences":differences.into_values().collect::<Vec<_>>() }),
    )
}

pub fn measure(
    c: &Catalog,
    plans: &[Plan],
    jobs: usize,
    repeats: usize,
    budget: &Budget,
) -> Result<Value> {
    ensure!(
        !plans.is_empty() && jobs > 0 && repeats > 0,
        "需要至少一个方案，线程数和重复次数必须大于零"
    );
    let total = plans.len().checked_mul(repeats).context("候选计数溢出")?;
    let start = Instant::now();
    let mut inputs = Vec::with_capacity(plans.len());
    let mut groups = BTreeMap::<Vec<u8>, Group>::new();
    for (index, plan) in plans.iter().enumerate() {
        let input =
            Input::from_plan(plan).with_context(|| format!("输入 {} 不能独立运行", index + 1))?;
        let group = match groups.entry(serde_json::to_vec(&plan.identity)?) {
            std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
            std::collections::btree_map::Entry::Vacant(slot) => slot.insert(Group {
                stage: input.load(c, budget)?,
                members: Vec::new(),
            }),
        };
        plan.check(&group.stage, budget)
            .with_context(|| format!("输入 {} 复验失败", index + 1))?;
        group.members.push(index);
        inputs.push(input);
    }
    let validation = start.elapsed();
    let start = Instant::now();
    let prefixes = groups
        .values()
        .map(|g| g.checkpoint(&inputs, plans, budget))
        .collect::<Result<Vec<_>>>()?;
    let setup = start.elapsed();
    let mut cases = Vec::with_capacity(inputs.len());
    for (group, checkpoint) in groups.values().zip(&prefixes) {
        for &i in &group.members {
            cases.push(Case {
                index: i,
                stage: &group.stage,
                plan: &plans[i],
                orders: &inputs[i].orders,
                checkpoint: checkpoint.as_ref(),
            });
        }
    }
    cases.sort_unstable_by_key(|case| case.index);
    let manifest: Vec<_> = cases.iter().map(|case| {
        json!({"input":case.index+1,"fingerprint":case.plan.fingerprint,
            "stage":case.plan.identity.stage,"seed":case.plan.identity.battle_seed,
            "frames":case.plan.outcome.events,"prefix_frames":case.checkpoint.and_then(Battle::tick).map_or(0, |t| t + 1)})
    }).collect();
    let mut modes = BTreeMap::new();
    for (name, workers, reuse) in [
        ("serial_full", 1, false),
        ("serial_prefix", 1, true),
        ("parallel_full", jobs.min(total), false),
        ("parallel_prefix", jobs.min(total), true),
    ] {
        if budget.should_stop() {
            break;
        }
        let preparation = if reuse { setup } else { Duration::ZERO };
        modes.insert(
            name,
            run(&cases, total, workers, reuse, preparation, budget)?,
        );
    }
    let complete = modes.len() == 4 && modes.values().all(|m| m["finished"] == true);
    let different = modes
        .values()
        .any(|m| m["differences"].as_array().is_some_and(|d| !d.is_empty()));
    Ok(
        json!({"format":"dtnext-benchmark-v1","model":crate::MODEL,"inputs":manifest,
        "repeats":repeats,"requested_per_mode":total,"identity_groups":groups.len(),
        "validation_us":micros(validation),"prefix_setup_us":micros(setup),"modes":modes,
        "status":if !complete {"interrupted"} else if different {"different"} else {"consistent"},
        "consistent":if different {Some(false)} else {complete.then_some(true)},
        "scope":"本地复演核对完整战果及轨迹摘要。按完整输入身份分组，在首个分歧帧前分支，相同操作仅缓存前半程。计时不含关卡加载和方案复验。吞吐按完成局数与墙钟时间计算，另列含前缀准备成本的吞吐。单局用时含创建或克隆、运行和生成战果。"}),
    )
}
