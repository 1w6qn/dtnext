use dtnext_rules::act5d0;

use crate::{persist, response, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act5d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid,
            now,
            persist::OP_ACT5D0,
            |state, package, now| {
                dtnext_rules::act5d0::edition_at(package, now, true).is_some()
                    || dtnext_rules::act5d0::retro_open(state)
            },
            dtnext_rules::act5d0::refresh,
        )
    }
}

activity_operation! {
    Act5D0ClaimReward { activity_id: String, reward_id: String }
    [OP_ACT5D0, "活动内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let reward_id = reward_id.as_str();
        let reward =
            act5d0::claim_milestone(&mut player.player, package, now, activity_id, reward_id)?;
        let reward = serde_json::to_vec(&reward)?;
        let delta = player.take_delta_part();
        Ok(response::act5d0_get_reward_body(&reward, delta.as_bytes()))
    }
}
