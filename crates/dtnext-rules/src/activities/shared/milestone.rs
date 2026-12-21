use dtnext_rules_core::prelude::*;
use crate::grant::grant_rewards_with_chars;

pub(in crate::activities) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

pub struct Claim {
    pub milestone_list: Vec<String>,
    pub items: Vec<Value>,
}

pub(in crate::activities) fn claimed(state: &mut PlayerState, path: &[&str]) -> serde_json::Result<Vec<String>> {
    state.get(path).filter(|value| !value.is_null())
        .map(serde_json::from_value).transpose().map(Option::unwrap_or_default)
}

pub(in crate::activities) fn request_reachable(
    rows: &[Milestone],
    requested: Option<&str>,
    points: i64,
) -> bool {
    requested.is_none_or(|id| rows.iter().any(|row| row.id == id && row.points <= points))
}

pub(in crate::activities) fn grant_reached<I: IntoIterator<Item = RewardBundle>>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    got_path: &[&str],
    mut got: Vec<String>,
    rows: Vec<Milestone>,
    requested: impl Fn(&String) -> bool,
    points: i64,
    mut resolve_reward: impl FnMut(&mut PlayerState, &str, RewardBundle) -> RuleResult<I>,
) -> RuleResult<Claim> {
    let mut milestone_list = Vec::new();
    let mut rewards = Vec::new();
    for row in rows {
        if row.points > points || got.contains(&row.id) || !requested(&row.id) {
            continue;
        }
        rewards.extend(resolve_reward(state, &row.id, row.reward)?);
        milestone_list.push(row.id);
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if !milestone_list.is_empty() {
        got.extend(milestone_list.iter().cloned());
        state.set_value(got_path, json!(got))?;
    }
    Ok(Claim { milestone_list, items })
}
