use bytes::Bytes;
use dtnext_rules::mission::{confirm_wolumonde_missions, WolumondeClaim};

use super::{
    persist, response, ActivityMissionClaim, ShardError, ShardReply, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn confirm_activity_mission(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        claim: ActivityMissionClaim,
    ) -> ShardResult {
        let (claim, encode): (WolumondeClaim<'_>, fn(&[u8], &[u8]) -> Vec<u8>) = match &claim {
            ActivityMissionClaim::Single(mission_id) => (
                WolumondeClaim::Single(mission_id),
                response::activity_confirm_mission_body,
            ),
            ActivityMissionClaim::List(mission_ids) => (
                WolumondeClaim::List(mission_ids),
                response::activity_confirm_mission_list_body,
            ),
            ActivityMissionClaim::Group(group_id) => (
                WolumondeClaim::Group(group_id),
                response::activity_confirm_mission_group_body,
            ),
        };
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_ACTIVITY_MISSION,
            |player, package| {
                let items = if matches!(activity_id, "act11d0" | "act5sre") {
                    let package = package
                        .ok_or_else(|| ShardError::unavailable("沃伦姆德活动内容包不可用"))?;
                    let outcome = confirm_wolumonde_missions(
                        &mut player.player,
                        package,
                        now,
                        activity_id,
                        claim,
                    )?;
                    serde_json::to_vec(&outcome.reward_items)
                        .map_err(|error| ShardError::internal(error.to_string()))?
                } else {
                    b"[]".to_vec()
                };
                let delta = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(encode(&items, delta.as_bytes())),
                    gzip: false,
                })
            },
        )
    }
}
