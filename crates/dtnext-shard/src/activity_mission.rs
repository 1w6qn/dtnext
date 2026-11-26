use bytes::Bytes;
use dtnext_rules::mission::{
    confirm_act24side_missions, confirm_wolumonde_missions, MissionOutcome, WolumondeClaim,
};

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
                let confirm = match activity_id {
                    "act11d0" | "act5sre" => {
                        Some(confirm_wolumonde_missions as fn(_, _, _, _, _) -> _)
                    }
                    "act24side" | "act24sre" => {
                        Some(confirm_act24side_missions as fn(_, _, _, _, _) -> _)
                    }
                    _ => None,
                };
                let items = if let Some(confirm) = confirm {
                    let package =
                        package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
                    let outcome: MissionOutcome =
                        confirm(&mut player.player, package, now, activity_id, claim)?;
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
