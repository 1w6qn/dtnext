use dtnext_rules_core::mission::{
    ActivityClaim, MissionOutcome, ACTIVITY_MISSION_TYPE, MISSION_STATE_ACTIVE,
    MISSION_STATE_CLAIMED, MissionDef, activity_missions, first_progress, set_node, state_of,
};
use dtnext_rules_core::prelude::*;
use crate::reward_claim::Selection;

#[derive(Clone, Copy)]
pub(in crate::multiplayer) enum Objective {
    Total(i64),
    Single(i64),
}

impl Objective {
    fn target(self) -> i64 {
        match self {
            Self::Total(count) => count,
            Self::Single(_) => 1,
        }
    }

    fn increment(self, observed: i64) -> i64 {
        match self {
            Self::Total(_) => observed,
            Self::Single(required) => i64::from(observed >= required),
        }
    }
}

pub(in crate::multiplayer) fn objective(mission: &MissionDef, activity: &str) -> Option<Objective> {
    let params = &mission.param;
    if mission.template_type != "0" || params.first()? != "0" || params.get(1)? != activity {
        return None;
    }
    let positive = |i: usize| params.get(i)?.parse::<i64>().ok().filter(|&n| n > 0);
    Some(match mission.template.as_str() {
        "ActAutoChessForceDamage" => Objective::Single(positive(3)?),
        "ActAutoChessForceKill" | "ActAutoChessSeasonPassGame" => Objective::Total(positive(3)?),
        "ActAutoChessSeasonPassRound" => Objective::Total(positive(4)?),
        "ActAutoChessSeasonBondEffectCnt" | "ActAutoChessSeasonBondEffectCntWithoutPassGame" => {
            Objective::Single(positive(4)?)
        }
        _ => return None,
    })
}

pub(in crate::multiplayer) fn update_objectives(
    state: &mut PlayerState,
    missions: &[MissionDef],
    activity: &str,
    observe: impl Fn(&MissionDef) -> i64,
) -> RuleResult {
    for mission in missions {
        let goal = objective(mission, activity).or_internal("卫戍协议任务配置无效")?;
        let target = goal.target();
        let (phase, value) = if state_of(state, ACTIVITY_MISSION_TYPE, &mission.id) == MISSION_STATE_CLAIMED {
            (MISSION_STATE_CLAIMED, target)
        } else {
            let previous = first_progress(state, mission).unwrap_or_default().value.max(0);
            (MISSION_STATE_ACTIVE, previous.saturating_add(goal.increment(observe(mission))))
        };
        set_node(state, mission, phase, target, value)?;
    }
    Ok(())
}

pub(super) struct MissionFacts<'a> {
    pub mode_id: &'a str,
    pub pass_round: u8,
    pub cleared: bool,
    pub active_bonds: &'a [(&'a str, i64)],
}

struct RegulationMissions(Vec<MissionDef>);

pub(super) fn update_missions(
    state: &mut PlayerState,
    package: &Package,
    activity: &str,
    now: i64,
    facts: Option<&MissionFacts<'_>>,
) -> RuleResult {
    let load = || activity_missions(package, activity).map(|(_, rows)| rows).unwrap_or_default();
    let cached;
    let missions = if activity == super::data::ACTIVITY_ID {
        cached = package.cached_projection(|| RegulationMissions(load()));
        if facts.is_none() {
            super::regulation_missions::reconcile_points(state, package, now, &cached.0)?;
        }
        &cached.0
    } else {
        &load()
    };
    update_objectives(state, missions, activity, |mission| {
        let Some(facts) = facts.filter(|facts| {
            (mission.count_end_ts < 0 || now <= mission.count_end_ts)
                && mission.param[2].split(';').any(|mode| mode == facts.mode_id)
        }) else { return 0 };
        match mission.template.as_str() {
            "ActAutoChessSeasonPassGame" => i64::from(facts.cleared),
            "ActAutoChessSeasonPassRound" => {
                i64::from(mission.param[3].parse::<u8>().is_ok_and(|round| facts.pass_round >= round))
            }
            "ActAutoChessSeasonBondEffectCnt" if !facts.cleared => 0,
            "ActAutoChessSeasonBondEffectCnt" | "ActAutoChessSeasonBondEffectCntWithoutPassGame" => facts.active_bonds.iter()
                .filter(|(id, _)| mission.param[3].split(';').any(|bond| bond == *id))
                .map(|(_, layer)| *layer)
                .max()
                .unwrap_or(0),
            _ => 0,
        }
    })
}

pub(in crate::multiplayer) fn claim_missions(
    state: &mut PlayerState,
    activity: &str,
    claim: ActivityClaim<'_>,
    missions: &[MissionDef],
    mut grant: impl FnMut(&mut PlayerState, &mut MissionOutcome, &[RewardBundle]) -> RuleResult,
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    let mut selected = Selection::missions(activity, claim).select_once();
    for meta in missions {
        if !selected(&meta.id) || state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) != MISSION_STATE_ACTIVE {
            continue;
        }
        let target = objective(meta, activity).or_internal("卫戍协议任务配置无效")?.target();
        if !first_progress(state, meta).is_some_and(|progress| progress.value >= target) {
            continue;
        }
        grant(state, &mut out, &meta.rewards)?;
        set_node(state, meta, MISSION_STATE_CLAIMED, target, target)?;
        state.record_rule("领取达标的卫戍协议任务奖励");
        out.changed = true;
    }
    Ok(out)
}

pub fn append_reward(out: &mut MissionOutcome, reward: &RewardBundle, count: i64) {
    let item = RewardBundle { count, ..reward.clone() };
    crate::grant::record_item(&mut out.items, &mut out.reward_items, item);
}

pub fn advance_daily(
    state: &mut PlayerState,
    path: &[&str],
    mut mission: Value,
    amount: i64,
    target: i64,
    reward: i64,
) -> RuleResult<(i64, i64)> {
    let previous = mission["process"].i64_or_zero().clamp(0, target);
    let process = previous.saturating_add(amount).min(target);
    let claimed = process >= target;
    mission["process"] = json!(process);
    mission["state"] = json!(i64::from(claimed));
    state.set_value(path, mission)?;
    Ok((process - previous, if claimed { reward } else { 0 }))
}
