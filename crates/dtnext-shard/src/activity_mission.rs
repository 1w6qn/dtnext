use bytes::Bytes;
use dtnext_rules::mission::{ActivityClaim, confirm_activity_missions};

use super::{
    ActivityMissionClaim, ShardError, ShardReply, ShardResult, ShardWorker, persist, response,
};

impl ShardWorker {
    pub(super) fn confirm_activity_mission(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        claim: ActivityMissionClaim,
    ) -> ShardResult {
        let (claim, encode): (ActivityClaim<'_>, fn(&[u8], &[u8]) -> Vec<u8>) = match &claim {
            ActivityMissionClaim::Single(mission_id) => (
                ActivityClaim::Single(mission_id),
                response::activity_confirm_mission_body,
            ),
            ActivityMissionClaim::List(mission_ids) => (
                ActivityClaim::List(mission_ids),
                response::activity_confirm_mission_list_body,
            ),
            ActivityMissionClaim::Group(group_id) => (
                ActivityClaim::Group(group_id),
                response::activity_confirm_mission_group_body,
            ),
        };
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_ACTIVITY_MISSION,
            |player, package| {
                let items = if matches!(
                    activity_id,
                    "act11d0" | "act5sre" | "act21side" | "act21sre" | "act24side" | "act24sre"
                        | "act19side" | "act19sre"
                        | "act25side" | "act25sre"
                        | "act29side" | "act29sre"
                        | dtnext_rules::act32side::ID
                        | "act36side"
                        | "act42side" | "act42sre"
                        | "act44side" | "act44sre"
                        | "act45side"
                        | dtnext_rules::act24side::COLLAB_SEQUEL
                        | dtnext_rules::arkodc::ACTIVITY_ID
                        | "act54side"
                ) || package.is_some_and(|package| {
                    dtnext_rules::boss_rush::is_activity(package, activity_id)
                }) {
                    let package =
                        package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
                    let outcome = confirm_activity_missions(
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
