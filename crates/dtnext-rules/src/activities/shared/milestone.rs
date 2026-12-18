use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::activities::shared::rewards::ActivityRewards;
use crate::RuleError;

pub(in crate::activities) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

pub(in crate::activities) fn request_reachable(
    rows: &[Milestone],
    requested: Option<&str>,
    points: i64,
) -> bool {
    requested.is_none_or(|id| rows.iter().any(|row| row.id == id && row.points <= points))
}

pub(in crate::activities) fn grant_reached(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    got_path: &[&str],
    mut got: Vec<String>,
    rows: Vec<Milestone>,
    requested: Option<&str>,
    points: i64,
    mut resolve_reward: impl FnMut(&mut PlayerState, &RewardBundle) -> Result<Vec<RewardBundle>, RuleError>,
) -> Result<(Vec<String>, Vec<Value>), RuleError> {
    let mut milestone_list = Vec::new();
    let mut rewards = Vec::new();
    for row in rows {
        if row.points > points
            || got.contains(&row.id)
            || requested.is_some_and(|id| id != row.id)
        {
            continue;
        }
        rewards.extend(resolve_reward(state, &row.reward)?);
        milestone_list.push(row.id);
    }
    let items = state.grant_rewards_with_chars(package, now, &rewards)?.reward_items;
    if !milestone_list.is_empty() {
        got.extend(milestone_list.iter().cloned());
        state.set_value(got_path, json!(got))?;
    }
    Ok((milestone_list, items))
}
