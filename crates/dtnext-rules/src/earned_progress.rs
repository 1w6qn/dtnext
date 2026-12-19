//! Explicit, no-cost settlement using genuine persisted eligibility and native rewards.
//! No new progression is inferred for battles, shopping, unopened archives, or expired events.

use dtnext_data::Package;
use serde::Serialize;
use dtnext_state::PlayerState;

use crate::{progression::medal::{MEDAL_CONTAINER, MEDAL_TABLE}, RuleError};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub introductions: usize,
    pub story_group_rewards: usize,
    pub story_trial_rewards: usize,
    pub clue_unlocks: usize,
    pub clue_rewards: usize,
    pub medals: usize,
    pub collection_rewards: usize,
    pub team_rewards: usize,
    pub holographic_rewards: usize,
    pub annihilation_caps: usize,
}

impl Counts {
    pub fn empty(&self) -> bool {
        self.introductions == 0 && self.story_group_rewards == 0
            && self.story_trial_rewards == 0 && self.clue_unlocks == 0
            && self.clue_rewards == 0 && self.medals == 0
            && self.collection_rewards == 0 && self.team_rewards == 0
            && self.holographic_rewards == 0
            && self.annihilation_caps == 0
    }
}

fn claim_unambiguous_medals(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<usize, RuleError> {
    let ids = state.object_keys(&["medal", "medals"]).unwrap_or_default();
    let mut settled = 0;
    for id in ids {
        let Some(groups) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, &id)
            .and_then(|medal| medal.list("MedalRewardGroup")) else { continue; };
        // A choice of reward groups is the player's decision.
        if groups.len() != 1 { continue; }
        let Some(group) = groups.table(0).and_then(|row| row.str("GroupId"))
            .filter(|id| !id.is_empty()) else { continue; };
        if crate::medal::reward_medal_v2(state, package, now, &id, group)?.finished {
            settled += 1;
        }
    }
    Ok(settled)
}

/// Calculate the exact same plan for a dry-run and a committed shard operation.
/// Every helper applies ordinary qualifications and receipts. The input remains
/// independent even if a late reward fails or writes nothing.
pub fn prepare(
    player: &PlayerState, package: &Package, now: i64,
) -> Result<(PlayerState, Counts), RuleError> {
    let mut draft = player.fork();
    let mut total = Counts::default();
    // One legitimate reward may qualify another category. Finish that short
    // chain in the same transaction or publish nothing if it does not settle.
    for _ in 0..8 {
        let mut step = draft.fork();
        let counts = settle_step(&mut step, package, now)?;
        if counts.empty() {
            return Ok((draft, total));
        }
        draft = step;
        total.introductions += counts.introductions;
        total.story_group_rewards += counts.story_group_rewards;
        total.story_trial_rewards += counts.story_trial_rewards;
        total.clue_unlocks += counts.clue_unlocks;
        total.clue_rewards += counts.clue_rewards;
        total.medals += counts.medals;
        total.collection_rewards += counts.collection_rewards;
        total.team_rewards += counts.team_rewards;
        total.holographic_rewards += counts.holographic_rewards;
        total.annihilation_caps += counts.annihilation_caps;
    }
    Err(RuleError::internal("已达成进度未收敛，未应用任何变更"))
}

fn settle_step(draft: &mut PlayerState, package: &Package, now: i64) -> Result<Counts, RuleError> {
    let introductions = crate::version_test_save::feature_guides::settle(draft, package, now)?;
    let (story_group_rewards, story_trial_rewards) =
        crate::story_review::settle_open_archive_rewards(draft, package, now)?;
    let (clue_unlocks, clue_rewards) =
        crate::mainline_clue::settle_eligible_clues(draft, package, now)?;
    let medals = claim_unambiguous_medals(draft, package, now)?;
    let (collection_rewards, team_rewards) =
        crate::version_test_save::collections::settle_earned_collection_rewards(draft, package, now)?;
    let holographic_rewards = crate::recal_rune::settle_earned_season_rewards(draft, package, now)?;
    let annihilation_caps = crate::settle_earned_ex_missions(draft, package, now)?;
    Ok(Counts { introductions, story_group_rewards, story_trial_rewards,
        clue_unlocks, clue_rewards, medals, collection_rewards, team_rewards,
        holographic_rewards, annihilation_caps })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE pointing to the matching e79 content package"]
    fn prepares_only_earned_cap_and_is_idempotent_in_e79() {
        let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap()).unwrap();
        let now = 1_797_664_334;
        let mut player = PlayerState::from_save_str(&json!({
            "status":{"level":120,"androidDiamond":19},
            "campaignsV2":{
                "campaignCurrentFee":123,"lastRefreshTs":now,
                "instances":{"camp_r_34":{"maxKills":350},"camp_r_25":{"maxKills":400}}
            },
            "inventory":{"example":10},
            "storyreview":{"groups":{},"tags":{}}
        }).to_string()).unwrap();
        let expected = player.version();
        let before_instances = player.get(&["campaignsV2", "instances"]);
        let (mut next, counts) = prepare(&player, &package, now).unwrap();
        assert_eq!(player.version(), expected);
        assert_eq!(player.get_i64(&["campaignsV2","missions","exterminateActivity_1"]), None);
        assert_eq!(counts.annihilation_caps, 3);
        assert_eq!(next.get_i64(&["campaignsV2","missions","exterminateActivity_1"]), Some(2));
        assert_ne!(next.get_i64(&["campaignsV2","missions","exterminateActivity_4"]), Some(2));
        assert_eq!(next.get_i64(&["status","androidDiamond"]), Some(19));
        assert_eq!(next.get_i64(&["inventory","example"]), Some(10));
        assert_eq!(next.get(&["storyreview","groups"]), Some(json!({})));
        assert_eq!(next.get(&["campaignsV2", "instances"]), before_instances);
        assert_eq!(next.get_i64(&["campaignsV2","campaignCurrentFee"]), Some(123));
        let (_, retry) = prepare(&next, &package, now).unwrap();
        assert!(retry.empty());
    }
}
