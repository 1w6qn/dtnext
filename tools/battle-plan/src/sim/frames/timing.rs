use super::*;
use crate::evidence::difference;

pub fn skill_timing(s: &Stage, plan: &Plan, skill: usize, b: &Budget) -> Result<Value> {
    plan.check(s, b)?;
    let input = Input::from_plan(plan)?;
    compare(s, &input, &plan.outcome, Some(&plan.fingerprint), skill, b)
}

pub fn input_timing(c: &Catalog, input: &Input, skill: usize, b: &Budget) -> Result<Value> {
    let stage = input.load(c, b)?;
    let initial = Battle::new(&stage, &input.orders, false)?.finish(b)?;
    compare(&stage, input, &initial.outcome, None, skill, b)
}

fn compare(
    s: &Stage,
    input: &Input,
    baseline: &Outcome,
    fingerprint: Option<&str>,
    skill: usize,
    b: &Budget,
) -> Result<Value> {
    let index = input
        .orders
        .iter()
        .enumerate()
        .filter(|(_, o)| matches!(o, Order::Skill(_)))
        .nth(skill.checked_sub(1).context("开技序号从 1 开始")?)
        .map(|(i, _)| i)
        .context("没有这次开技")?;
    let t = input.orders[index].tick();
    let mut cases = Vec::new();
    for delta in [-1i32, 0, 1] {
        let Some(tick) = t.checked_add_signed(delta) else {
            cases.push(json!({"shift":delta,"status":"invalid","reason":"negative_tick"}));
            continue;
        };
        let mut orders = input.orders.clone();
        if let Order::Skill(a) = &mut orders[index] {
            a.tick = tick;
        }
        orders.sort_by_key(Order::tick);
        let value = match evaluate(s, &input.orders, &orders, t.min(tick), baseline, b) {
            Ok(mut value) => {
                value["shift"] = delta.into();
                value["tick"] = tick.into();
                value
            }
            Err(error) if b.should_stop() || delta == 0 => return Err(error),
            Err(error) => {
                json!({"shift":delta,"tick":tick,"status":"invalid","reason":format!("{error:#}")})
            }
        };
        cases.push(value);
    }
    Ok(
        json!({"format":"dtnext-skill-timing-v1","identity":s.identity,"client_verified":false,
        "source_fingerprint":fingerprint,"input_hash":hash(&s.identity,&input.orders)?,"skill":skill,"order":input.orders[index],"cases":cases}),
    )
}

fn evaluate(
    stage: &Stage,
    base: &[Order],
    orders: &[Order],
    start: u32,
    original: &Outcome,
    b: &Budget,
) -> Result<Value> {
    let mut reference = Battle::new(stage, base, true)?;
    if start > 0 {
        reference.advance_to(start - 1, b)?;
    }
    let mut changed = reference.branch(orders)?;
    let (first, combat) = divergence(&mut reference, &mut changed, b)?;
    let normalized = reference.finish(b)?;
    ensure!(normalized.outcome == *original, "timing_baseline_diverged");
    let result = changed.finish(b)?;
    Ok(
        json!({"status":result.assessment.status,"input_hash":result.input_hash,"outcome":result.outcome,
        "assessment":result.assessment,"first_difference":first,"first_combat_effect":combat}),
    )
}

fn combat_effects(w: &World) -> Value {
    let effects: Vec<_> = w
        .journal
        .iter()
        .flatten()
        .filter(|event| {
            !matches!(
                event["kind"].as_str(),
                Some("skill" | "toggle" | "skill_end")
            )
        })
        .collect();
    json!({"events":effects,"dp":w.dp,"lives":w.lives})
}

pub(super) fn divergence(
    reference: &mut Battle<'_>,
    changed: &mut Battle<'_>,
    b: &Budget,
) -> Result<(Option<Value>, Option<Value>)> {
    let mut first = None;
    let mut combat = None;
    while changed.end.is_none() && reference.end.is_none() {
        reference.step(b)?;
        changed.step(b)?;
        let tick = Some(u64::from(reference.world.tick));
        let left = &reference.world;
        let right = &changed.world;
        if first.is_none() && (left.trace != right.trace || left.journal != right.journal) {
            first = difference(tick, "", &reference.snapshot()?, &changed.snapshot()?);
        }
        if combat.is_none()
            && (left.journal != right.journal || left.dp != right.dp || left.lives != right.lives)
        {
            combat = difference(tick, "", &combat_effects(left), &combat_effects(right));
        }
        if first.is_some() && combat.is_some() {
            break;
        }
    }
    Ok((first, combat))
}
