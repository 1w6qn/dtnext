//! Optional polishing of the first replayable solution. Only remove commands;
//! never retime a committed prefix or trade a perfect result for a shorter one.
use crate::{
    sim::{End, Plan, World},
    stage::Stage,
};
use anyhow::Result;
use dtnext_plan_stream::Budget;

pub fn compact(s: &Stage, p: &mut Plan, b: &Budget) -> Result<()> {
    if p.outcome.end != End::Perfect || b.should_stop() {
        return Ok(());
    }
    let start = World::observe(s, &p.observation, b)?;
    let trim = |trial: Plan| {
        if b.should_stop() {
            return None;
        }
        let candidate = trial.replay_perfect(s, start.clone(), b).ok().flatten()?;
        candidate.check(s, b).ok()?;
        Some(candidate)
    };
    // Drop suffix deployments first; an earlier unit may earn DP for them.
    for i in (0..p.actions.len()).rev() {
        if b.should_stop() {
            break;
        }
        let mut trial = p.clone();
        let id = trial.actions.remove(i).operator;
        trial.skills.retain(|a| a.operator != id);
        if let Some(trial) = trim(trial) {
            *p = trial
        }
    }
    // First try whole skill groups. This keeps long maps bounded if they
    // repeatedly trigger a stat buff that the plan never needed.
    let mut chunk = p.skills.len().max(1).next_power_of_two();
    let mut passes = 0;
    while chunk > 0 && passes < 128 {
        let mut j = 0;
        while j < p.skills.len() && passes < 128 {
            if b.should_stop() {
                return Ok(());
            }
            let mut trial = p.clone();
            trial.skills.drain(j..(j + chunk).min(p.skills.len()));
            passes += 1;
            if let Some(trial) = trim(trial) {
                *p = trial
            } else {
                j += chunk
            }
        }
        chunk /= 2;
    }
    Ok(())
}
