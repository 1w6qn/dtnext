use dtnext_rules_core::mission::{
    ActivityClaim, MissionOutcome, ACTIVITY_MISSION_TYPE, MISSION_STATE_ACTIVE,
    MISSION_STATE_CLAIMED, write_mission_node, MissionDef, activity_missions,
};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::merge_items;
use crate::grant::grant_rewards_with_chars;

pub fn mission_path(id: &str) -> [&str; 4] {
    dtnext_rules_core::mission::state_path(ACTIVITY_MISSION_TYPE, id)
}

pub fn write_mission(state: &mut PlayerState, id: &str, target: i64, value: i64) -> RuleResult {
    write_mission_node(state, ACTIVITY_MISSION_TYPE, id, MISSION_STATE_ACTIVE, target, value)?;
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
        &cached.0
    } else {
        &load()
    };
    for mission in missions {
        let target = some_or!(mission_target(mission, activity), continue);
        let path = mission_path(&mission.id);
        let saved = state.get(&path).unwrap_or_default();
        if saved["state"] == MISSION_STATE_CLAIMED {
            continue;
        }
        let previous = saved["progress"][0]["value"].i64_or_zero();
        let updated = facts
            .filter(|facts| {
                (mission.count_end_ts < 0 || now <= mission.count_end_ts)
                    && mission.param[2]
                        .split(';')
                        .any(|mode| mode == facts.mode_id)
            })
            .map_or(previous, |facts| mission_progress(mission, facts, previous));
        let value = updated.min(target).max(previous);
        if saved["state"] != MISSION_STATE_ACTIVE
            || saved["progress"][0]["target"] != target
            || value != previous
        {
            write_mission(state, &mission.id, target, value)?;
        }
    }
    Ok(())
}

fn mission_target(mission: &MissionDef, activity: &str) -> Option<i64> {
    if mission.template_type != "0"
        || mission.param.first()?.as_str() != "0"
        || mission.param.get(1)?.as_str() != activity
    {
        return None;
    }
    let index = match mission.template.as_str() {
        "ActAutoChessSeasonPassGame" => 3,
        "ActAutoChessSeasonPassRound"
        | "ActAutoChessSeasonBondEffectCnt"
        | "ActAutoChessSeasonBondEffectCntWithoutPassGame" => 4,
        _ => return None,
    };
    mission
        .param
        .get(index)?
        .parse::<i64>()
        .ok()
        .filter(|target| *target > 0)
}

fn mission_progress(mission: &MissionDef, facts: &MissionFacts<'_>, previous: i64) -> i64 {
    match mission.template.as_str() {
        "ActAutoChessSeasonPassGame" => previous.saturating_add(i64::from(facts.cleared)),
        "ActAutoChessSeasonPassRound" => {
            let required = mission.param[3].parse::<u8>().unwrap_or(u8::MAX);
            previous.saturating_add(i64::from(facts.pass_round >= required))
        }
        "ActAutoChessSeasonBondEffectCnt" if !facts.cleared => previous,
        _ => facts
            .active_bonds
            .iter()
            .filter(|(id, _)| mission.param[3].split(';').any(|bond| bond == *id))
            .map(|(_, layer)| *layer)
            .fold(previous, i64::max),
    }
}

pub(super) fn season_missions<'a>(
    missions: &'a [MissionDef],
    activity: &'a str,
) -> impl Iterator<Item = (&'a str, i64, &'a [RewardBundle])> {
    missions.iter().filter_map(move |mission| {
        let target = mission_target(mission, activity)?;
        Some((mission.id.as_str(), target, mission.rewards.as_slice()))
    })
}

pub fn claim_missions<'a>(
    state: &mut PlayerState,
    activity: &str,
    claim: ActivityClaim<'_>,
    missions: impl Iterator<Item = (&'a str, i64, &'a [RewardBundle])>,
    mut grant: impl FnMut(&mut PlayerState, &mut MissionOutcome, &[RewardBundle]) -> RuleResult,
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    for (id, target, rewards) in missions {
        let selected = match claim {
            ActivityClaim::Single(wanted) => id == wanted,
            ActivityClaim::List(ids) => ids.iter().any(|wanted| id == wanted),
            ActivityClaim::Group(group) => group == activity,
        };
        if !selected {
            continue;
        }
        let path = mission_path(id);
        let mut node = some_or!(state.get(&path), continue);
        if node["state"] != MISSION_STATE_ACTIVE
            || node["progress"][0]["value"].as_i64().is_none_or(|value| value < target)
        {
            continue;
        }
        grant(state, &mut out, rewards)?;
        node["state"] = json!(MISSION_STATE_CLAIMED);
        state.set_value(&path, node)?;
        out.changed = true;
    }
    Ok(out)
}

pub fn append_reward(out: &mut MissionOutcome, reward: &RewardBundle, count: i64) {
    merge_items(&mut out.items, vec![GrantedItem {
        id: reward.id.clone(),
        ty: reward.item_type.clone(),
        count,
    }]);
    out.reward_items.push(json!({
        "id": reward.id, "type": reward.item_type, "count": count, "charGet": null,
    }));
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

#[derive(Default)]
pub struct MilestoneClaim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

impl MilestoneClaim {
    pub(in crate::multiplayer) fn grant(
        mut self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        activity: &str,
        path: &[&str],
        got: Vec<Value>,
        rewards: &[RewardBundle],
    ) -> RuleResult<Self> {
        self.items = grant_rewards_with_chars(state, package, now, rewards)?.reward_items;
        state.set_value(path, Value::Array(got))?;
        self.medals = crate::medal_progress::settle_ungrouped_medals(state, package, now, activity)?;
        Ok(self)
    }
}
