use crate::player_ops::activity::ActivityMissionClaim;
use dtnext_rules::mission::{ActivityClaim, confirm_activity_missions};

use crate::{
    persist, response, ShardError, ShardReply, ShardResult,
    ShardWorker,
};

impl ShardWorker {
    pub(crate) fn confirm_activity_mission(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        claim: ActivityMissionClaim,
    ) -> ShardResult {
        let (claim, encode): (ActivityClaim<'_>, fn(&[u8], &[u8]) -> Vec<u8>) = match &claim {
            ActivityMissionClaim::Single(mission_id) => (
                ActivityClaim::Single(mission_id),
                response::activity_missions_confirm_mission_body,
            ),
            ActivityMissionClaim::List(mission_ids) => (
                ActivityClaim::List(mission_ids),
                response::activity_missions_confirm_mission_list_body,
            ),
            ActivityMissionClaim::Group(group_id) => (
                ActivityClaim::Group(group_id),
                response::activity_missions_confirm_mission_group_body,
            ),
        };
        if activity_id == dtnext_rules::rune::ACTIVITY_ID {
            return self.claim_act5d1(uid, now, claim, encode);
        }
        self.request(uid, now, persist::OP_ACTIVITY_MISSION)
            .commit_events(|player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
                let outcome = confirm_activity_missions(
                    &mut player.player, package, now, activity_id, claim,
                )?;
                let items = serde_json::to_vec(&outcome.reward_items)?;
                let delta = player.take_delta_part();
                let bytes = encode(&items, delta.as_bytes());
                Ok(ShardReply::plain(bytes))
            })
    }
}
