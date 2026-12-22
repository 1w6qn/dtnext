mod margin {
    //! Measure tolerance of an exact, already verified suffix. This is not a
    //! probability model: it tests late starts and stalls at command boundaries.
    use crate::{
        DISCLAIMER,
        roster::FPS,
        sim::{End, Plan, World},
        stage::Stage,
    };
    use anyhow::{Result, ensure};
    use dtnext_plan_stream::Budget;
    use serde_json::{Value, json};

    pub fn inspect(s: &Stage, p: &Plan, frames: u32, b: &Budget) -> Result<Value> {
        p.check(s, b)?;
        ensure!(
            p.outcome.end == End::Perfect,
            "仅对模型零漏敌方案评估时序余量"
        );
        let base = World::observe(s, &p.observation, b)?;
        let mut ticks = p
            .actions
            .iter()
            .map(|v| (v.tick, "deploy", &v.operator))
            .chain(p.skills.iter().map(|v| (v.tick, "skill", &v.operator)))
            .collect::<Vec<_>>();
        ticks.sort_by_key(|a| a.0);
        let mut count = 0;
        let mut assess = |begin: u32, delay: u32| -> Option<Value> {
            count += 1;
            let mut pos = p.actions.clone();
            for item in pos.iter_mut().filter(|a| a.tick >= begin) {
                item.tick += delay
            }
            let mut skills = p.skills.clone();
            for item in skills.iter_mut().filter(|v| v.tick >= begin) {
                item.tick += delay
            }
            let mut w = base.clone();
            match w.replay(s, &pos, &skills, b) {
                Ok(o) if o.end == End::Perfect => None,
                Ok(o) => Some(json!({"end":o.end,"leaked":o.leaked,"kills":o.kills,
                "first_leak":o.first_leak,"first_death":o.first_death})),
                Err(err) => Some(json!({"end":"invalid","reason":err.to_string()})),
            }
        };
        let mut prefix = 0;
        let mut uniform = Vec::new();
        if !ticks.is_empty() {
            for delay in 1..=frames {
                let failure = assess(0, delay);
                if failure.is_none() && prefix + 1 == delay {
                    prefix = delay
                }
                uniform.push(json!({"delay":delay,"perfect":failure.is_none(),"failure":failure}))
            }
        }
        // Bound the optional report on very long recordings. Each sample moves
        // exactly this command *and all later commands*, never a committed prefix.
        let mut critical = Vec::new();
        let checks = ticks.len().min(512);
        for i in 0..checks {
            let n = if checks <= 1 {
                0
            } else {
                i * (ticks.len() - 1) / (checks - 1)
            };
            let (tick, action, operator) = ticks[n];
            if let Some(failure) = assess(tick, frames) {
                critical.push(json!({"index":n,"tick":tick,"action":action,"operator":operator,"failure":failure}))
            }
        }
        Ok(
            json!({"scope":DISCLAIMER,"client_verified":false,"identity":p.identity,"fingerprint":p.fingerprint,
                "warnings":s.warnings,"trials":count,"requested_frames":frames,"fps":FPS,
                "continuous_start_margin_frames":(!ticks.is_empty()).then_some(prefix),"uniform_shifts":uniform,
                "suffix_delay_frames":frames,"suffix_count":ticks.len(),"suffix_samples":checks,
                "all_boundaries_tested":ticks.len()==checks,"critical_boundaries":critical,
                "elapsed_us":b.elapsed().as_micros().min(u64::MAX as u128) as u64
            }),
        )
    }
}

mod shorten {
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
}
