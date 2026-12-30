use super::{
    Catalog, Entry, Observed, Schedule, SpawnScore, Spawns, anchors::Capture, ordering::dispatch,
    record::SampleResult, spawns,
};
use dtnext_plan_stream::Budget;
use serde_json::{Value, json};

// 各候选用临时计数器分别核对，不能由观测反选候选，再将结果计入训练或留出。
fn candidate(entry: &Entry, plan: SampleResult<&Schedule>, obs: &Observed) -> Value {
    let mut row = json!({"stage":entry.id,"difficulty":entry.difficulty,"asset":entry.asset});
    let plan = match plan {
        Ok(plan) => plan,
        Err(reason) => {
            row["error"] = reason.into();
            return row;
        }
    };
    row["random_schedule"] = plan.random.into();
    row["spawns"] = SpawnScore::default().compare(plan, obs).0;
    if let (Some(order), Some(slots)) = (&plan.order, &plan.slots) {
        let queue = dispatch(slots);
        let seen = &obs.spawn_order;
        let n = queue.len().min(seen.len());
        let mut prefix = Spawns::new();
        let mut tail = Spawns::new();
        for (index, &i) in queue.iter().enumerate() {
            let counts = if index < n { &mut prefix } else { &mut tail };
            *counts.entry(order[i].clone()).or_default() += 1;
        }
        let planned = |i: usize| json!({"enemy":order[i],"slot":slots[i]});
        let last = (0..n)
            .rev()
            .find(|&j| order[queue[j]] != seen[j])
            .map(|j| json!({"index":j,"expected":planned(queue[j]),"observed":seen[j]}));
        row["dispatch_tail"] = json!({
            "prefix_count_differences":spawns::compare_counts(&prefix, &obs.spawned).1,
            "last_order_difference_in_overlap":last,
            "unobserved":queue.len() - n,"unobserved_by_enemy":tail,
            "first_unobserved":queue.get(n).copied().map(planned),
            "overrun":seen.len() - n,"overrun_by_enemy":spawns::count(&seen[n..]),
            "first_overrun":seen.get(n),
        });
    }
    row
}

pub(super) fn resolve(
    c: &Catalog,
    entries: &[&Entry],
    seed: i32,
    seen: &Observed,
    clock: &Capture,
    budget: &Budget,
    conflict: &mut Option<Value>,
) -> SampleResult<Schedule> {
    let (entry, rest) = entries.split_first().ok_or("stage_not_indexed")?;
    let mut first = Schedule::load(c, entry, seed, seen, clock, budget)?;
    if rest.is_empty() {
        return Ok(first);
    }
    let mut others = Vec::with_capacity(rest.len());
    let mut counts_differ = false;
    let mut order_differs = false;
    let mut slots_differ = false;
    for e in rest {
        let result = if counts_differ && budget.should_stop() {
            Err("interrupted")
        } else {
            Schedule::load(c, e, seed, seen, clock, budget)
        };
        match &result {
            Ok(other) => {
                counts_differ |= other.expected != first.expected;
                order_differs |= other.order != first.order;
                slots_differ |= other.slots != first.slots;
            }
            // 原来的首次数量冲突已决定排除原因。之后的失败只归入对应候选。
            Err(reason) if !counts_differ => return Err(*reason),
            Err(_) => {}
        }
        others.push(result);
    }
    if counts_differ || order_differs || slots_differ {
        let candidates = entries
            .iter()
            .zip(
                std::iter::once(Ok(&first))
                    .chain(others.iter().map(|r| r.as_ref().map_err(|&e| e))),
            )
            .map(|(entry, plan)| candidate(entry, plan, seen))
            .collect::<Vec<_>>();
        *conflict = Some(json!({
            "asset":first.asset,"seed":seed,"resource_version_recorded":seen.version_recorded,
            "battle_end":seen.battle_end,"aggregate":seen.aggregate,"observed":seen.spawn_order.len(),
            "counts_differ":counts_differ,"order_differs":order_differs,"slots_differ":slots_differ,
            "candidates":candidates,
        }));
    }
    if counts_differ {
        return Err("ambiguous_stage_spawns");
    }
    for plan in others {
        first.merge(plan?);
    }
    Ok(first)
}
