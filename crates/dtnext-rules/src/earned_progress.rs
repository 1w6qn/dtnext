// 仅结算存档已证明的免费奖励。不能据此补建作战、购买或过期活动进度。

use dtnext_rules_core::prelude::*;
use serde::Serialize;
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

fn claim_unambiguous_medals(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<usize> {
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

pub fn prepare(player: &PlayerState, package: &Package, now: i64) -> RuleResult<(PlayerState, Counts)> {
    let mut draft = player.fork();
    let mut total = Counts::default();
    // 领取一种奖励可能解锁另一种，须在同一事务内完成连锁结算。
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

fn settle_step(draft: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Counts> {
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
