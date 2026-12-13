use crate::player_ops::activity::ActivityMissionClaim;
use dtnext_rules::mission::{ActivityClaim, collection, confirm_activity_missions, main_buff, mission_only};

use crate::{
    anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult,
    ShardWorker,
};

impl ShardWorker {
    pub(crate) fn refresh_main_buff(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid, now, persist::OP_MAIN_BUFF, main_buff::needs_refresh, main_buff::refresh,
        )
    }

    pub(crate) fn refresh_collection(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid, now, persist::OP_COLLECTION, collection::needs_refresh, collection::refresh,
        )
    }

    pub(crate) fn claim_collection_rewards(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        index: i64,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_COLLECTION, "活动内容包不可用", |player, package| {
            let items =
                collection::claim_milestone(&mut player.player, package, now, activity_id, index)?;
            let items = serde_json::to_vec(&items)?;
            let delta = player.take_delta_part();
            Ok(response::activity_get_collection_reward_body(
                &items,
                delta.as_bytes(),
            ))
        })
    }

    pub(crate) fn refresh_mission_only(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !mission_only::reward_open(&package, now)
            && !mission_only::has_entry(&mut self.player_mut(uid).map_err(anyhow_to_shard)?.player)
        {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_ACTIVITY_MISSION, mission_only::refresh)
    }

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
        if activity_id == dtnext_rules::rune::ACTIVITY_ID {
            return self.claim_act5d1(uid, now, claim, encode);
        }
        self.commit_event_request(
            uid,
            now,
            persist::OP_ACTIVITY_MISSION,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
                let outcome = confirm_activity_missions(
                    &mut player.player, package, now, activity_id, claim,
                )?;
                let items = serde_json::to_vec(&outcome.reward_items)?;
                let delta = player.take_delta_part();
                let bytes = encode(&items, delta.as_bytes());
                Ok(ShardReply::plain(bytes))
            },
        )
    }
}
