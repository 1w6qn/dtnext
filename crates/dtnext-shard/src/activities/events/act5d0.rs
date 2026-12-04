use dtnext_rules::act5d0;

use crate::{ShardError, ShardResult, ShardWorker, persist, response};

impl ShardWorker {
    pub(crate) fn refresh_act5d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid, now, persist::OP_ACT5D0,
            |state, package, now| {
                dtnext_rules::act5d0::edition_at(package, now, true).is_some()
                    || dtnext_rules::act5d0::retro_open(state)
            },
            dtnext_rules::act5d0::refresh,
        )
    }

    pub(crate) fn act5d0_claim_reward(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        reward_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT5D0, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
            let reward =
                act5d0::claim_milestone(&mut player.player, package, now, activity_id, reward_id)?;
            let reward = serde_json::to_vec(&reward)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            let delta = player.take_delta_part();
            Self::tower_bytes(response::act5d0_get_reward_body(&reward, delta.as_bytes()))
        })
    }
}
