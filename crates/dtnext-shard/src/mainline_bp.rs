use crate::player_ops::activity::MainlineBpClaim;
use dtnext_rules::mainline_bp::{self, Claim};

use super::{
    ShardError, ShardResult, ShardWorker, persist,
    response,
};

impl ShardWorker {
    pub(super) fn refresh_mainline_bp(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid, now, persist::OP_MAINLINE_BP, mainline_bp::needs_refresh, mainline_bp::refresh,
        )
    }

    pub(super) fn claim_mainline_bp(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        claim: MainlineBpClaim,
    ) -> ShardResult {
        let (claim, encode): (Claim<'_>, fn(&[u8], &[u8]) -> Vec<u8>) = match &claim {
            MainlineBpClaim::Milestone(id) => (
                Claim::Milestone(id),
                response::mainline_bp_reward_milestone_body,
            ),
            MainlineBpClaim::All(count) => {
                (Claim::All(*count), response::mainline_bp_reward_all_body)
            }
            MainlineBpClaim::Infinite(count) => (
                Claim::Infinite(*count),
                response::mainline_bp_reward_inf_body,
            ),
        };
        self.commit_package_request(uid, now, persist::OP_MAINLINE_BP, "活动内容包不可用", |player, package| {
            let items = mainline_bp::claim(&mut player.player, package, now, activity_id, claim)?;
            let rewards: Vec<_> = items
                .iter()
                .map(dtnext_rules::GrantedItem::to_json)
                .collect();
            let rewards = serde_json::to_vec(&rewards)?;
            let delta = player.take_delta_part();
            Ok(encode(&rewards, delta.as_bytes()))
        })
    }
}
