use dtnext_rules::act36side;
use serde_json::json;

use crate::{ShardError, ShardResult, ShardWorker, persist, response};

impl ShardWorker {
    pub(crate) fn refresh_act36side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT36SIDE, act36side::refresh)
    }

    pub(crate) fn act36side_claim(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT36SIDE, "泰拉饭内容包不可用", |player, package| {
            let reward = act36side::claim(&mut player.player, package, now, activity_id)?;
            let reward = serde_json::to_vec(&reward)?;
            let delta = player.take_delta_part();
            Ok(response::act36side_confirm_dex_nav_reward_body(
                &reward,
                delta.as_bytes(),
            ))
        })
    }
}

pub(crate) fn with_unlock_push(
    push: Option<Vec<u8>>,
    unlock: &act36side::HandbookUnlock,
) -> Result<Option<Vec<u8>>, ShardError> {
    if unlock.is_empty() {
        return Ok(push);
    }
    crate::activities::push::append_encoded(
        push,
        [json!({"path": "act36sideUnlockHandBook", "payload": unlock})],
    )
}
