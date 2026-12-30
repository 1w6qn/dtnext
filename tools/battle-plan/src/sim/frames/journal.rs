use super::*;
use crate::stage::{STEP_SECONDS, STEP_UNITS, UNITS_PER_SECOND};

// ReplayController 的时钟参数由 GameModeMeta 和动态配置选择，录像本体不保存这两个开关。
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReplayClock {
    Fixed,
    Deterministic,
    FloatAccumulator,
}

pub(crate) struct JournalLog<'a> {
    pub order: &'a Order,
    pub seconds: f64,
    pub signature: Option<u64>,
}

#[derive(Serialize)]
pub(crate) struct Attempt {
    index: usize,
    first_due: u32,
    attempts: u32,
    applied: Option<u32>,
    discarded_by: Option<usize>,
    first_failure: Option<String>,
}

pub(crate) struct Replay {
    pub attempts: Vec<Attempt>,
    pub effective: Vec<Order>,
    pub outcome: Outcome,
    pub assessment: Assessment,
    pub pending: Vec<usize>,
    pub unread: usize,
}

impl ReplayClock {
    pub fn due(self, logs: &[JournalLog<'_>]) -> Result<Vec<u32>> {
        const STEP: i64 = STEP_UNITS as i64 * (health::UNIT / UNITS_PER_SECOND as i64);
        let correction = if matches!(self, Self::Deterministic) {
            STEP / 2
        } else {
            0
        };
        let mut sum = 0f32;
        let mut frame = 0;
        let mut due = Vec::with_capacity(logs.len());
        for log in logs {
            ensure!(
                log.seconds.is_finite() && log.seconds >= 0.,
                "invalid_replay_timestamp"
            );
            let threshold = health::fixed(log.seconds as f32) - correction - health::EPSILON;
            // ResetAll 清零计数。OnTick 先加时再派发，故第 n 次加时对应本地下标 n-1。
            let tick = if matches!(self, Self::FloatAccumulator) {
                while frame <= MAX_TIME && (frame == 0 || health::fixed(sum) < threshold) {
                    sum += STEP_SECONDS as f32;
                    frame += 1;
                }
                ensure!(
                    health::fixed(sum) >= threshold,
                    "replay_timestamp_out_of_range"
                );
                frame - 1
            } else {
                let frame = (threshold.max(0) as u64).div_ceil(STEP as u64).max(1);
                u32::try_from(frame - 1).context("replay_timestamp_out_of_range")?
            };
            ensure!(
                due.last().is_none_or(|n| *n <= tick),
                "non_monotonic_replay"
            );
            due.push(tick);
        }
        Ok(due)
    }
}

impl Order {
    pub(crate) fn at_tick(&self, t: u32) -> Self {
        let mut order = self.clone();
        match &mut order {
            Order::Deploy(a) => a.tick = t,
            Order::Skill(a) => a.tick = t,
            Order::Withdraw { tick, .. }
            | Order::PlaceCrate { tick, .. }
            | Order::WithdrawCrate { tick, .. }
            | Order::Device { tick, .. } => *tick = t,
        }
        order
    }
}

fn execute(
    stage: &Stage,
    world: &mut World,
    log: &JournalLog<'_>,
    signatures: &mut BTreeMap<String, u64>,
    budget: &Budget,
) -> Result<()> {
    if let Order::Skill(Activation { operator, .. }) | Order::Withdraw { operator, .. } = log.order
        && let (Some(&sig), Some(expected)) = (signatures.get(operator), log.signature)
    {
        ensure!(sig == expected, "replay_signature_mismatch");
    }
    // 失败指令留到下一帧。费用、随机数和衍生触发都只随成功指令提交。
    let mut candidate = world.clone();
    candidate.apply_order(stage, log.order, budget)?;
    if let Order::Deploy(a) = log.order {
        if let Some(signature) = log.signature {
            signatures.insert(a.operator.clone(), signature);
        } else {
            signatures.remove(&a.operator);
        }
    }
    *world = candidate;
    Ok(())
}

pub(crate) fn run_journal(
    stage: &Stage,
    logs: &[JournalLog<'_>],
    due: &[u32],
    budget: &Budget,
) -> Result<Replay> {
    ensure!(logs.len() == due.len(), "replay_clock_length");
    let mut attempts: Vec<_> = due
        .iter()
        .enumerate()
        .map(|(index, &first_due)| Attempt {
            index,
            first_due,
            attempts: 0,
            applied: None,
            discarded_by: None,
            first_failure: None,
        })
        .collect();
    let mut effective = Vec::with_capacity(logs.len());
    let mut world = World::initial(stage);
    let mut pending = Vec::<usize>::new();
    let mut processing = Vec::new();
    let mut signatures = BTreeMap::new();
    let mut next = 0;
    let end = loop {
        world.begin_frame(stage, budget)?;
        let t = world.tick;
        // 先轮询旧失败项，逐个处理本帧到时的新项。失败不阻塞后续操作。
        std::mem::swap(&mut pending, &mut processing);
        while next < logs.len() && due[next] <= t {
            processing.push(next);
            next += 1;
        }
        for i in processing.drain(..) {
            let log = &logs[i];
            let status = &mut attempts[i];
            status.attempts += 1;
            match execute(stage, &mut world, log, &mut signatures, budget) {
                Ok(()) => {
                    status.applied = Some(t);
                    effective.push(log.order.at_tick(t));
                    if let Order::Deploy(_) = log.order
                        && let Some(sig) = log.signature
                    {
                        pending.retain(|&older| {
                            let obsolete = logs[older].signature == Some(sig)
                                && matches!(logs[older].order, Order::Withdraw { .. });
                            if obsolete {
                                attempts[older].discarded_by = Some(i);
                            }
                            !obsolete
                        });
                    }
                }
                Err(e) if budget.should_stop() => return Err(e),
                Err(e) => {
                    status
                        .first_failure
                        .get_or_insert_with(|| e.root_cause().to_string());
                    pending.push(i);
                }
            }
        }
        if let Some(end) = world.complete_frame(stage, budget)? {
            break end;
        }
    };
    Ok(Replay {
        attempts,
        effective,
        pending,
        unread: logs.len() - next,
        outcome: world.outcome(stage, end),
        assessment: Assessment::new(stage, &world),
    })
}
