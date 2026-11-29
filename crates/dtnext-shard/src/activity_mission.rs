use bytes::Bytes;
use dtnext_rules::mission::{ActivityClaim, collection, confirm_activity_missions, main_buff, mission_only};

use super::{
    anyhow_to_shard, persist, response, ActivityMissionClaim, ShardError, ShardReply, ShardResult,
    ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_main_buff(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if main_buff::needs_refresh(state, &package, now) {
            self.commit_user_request_checked(uid, now, persist::OP_MAIN_BUFF, |player, _| {
                main_buff::refresh(&mut player.player, &package, now)?;
                Self::tower_bytes(Vec::new())
            })?;
        }
        Ok(())
    }

    pub(super) fn refresh_collection(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !collection::needs_refresh(
            &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player,
            &package,
            now,
        ) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_COLLECTION, |player, _| {
            collection::refresh(&mut player.player, &package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn claim_collection_rewards(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        index: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_COLLECTION, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
            let items =
                collection::claim_milestone(&mut player.player, package, now, activity_id, index)?;
            let items = serde_json::to_vec(&items)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            let delta = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::activity_get_collection_reward_body(
                    &items,
                    delta.as_bytes(),
                )),
                gzip: false,
            })
        })
    }

    pub(super) fn refresh_mission_only(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !mission_only::reward_open(&package, now)
            && !mission_only::has_entry(&mut self.player_mut(uid).map_err(anyhow_to_shard)?.player)
        {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_ACTIVITY_MISSION, |player, _| {
            mission_only::refresh(&mut player.player, &package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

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
        if activity_id == dtnext_rules::rune::ACTIVITY_ID {
            return self.claim_act5d1(uid, now, claim, encode);
        }
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_ACTIVITY_MISSION,
            |player, package| {
                let items = if matches!(
                    activity_id,
                    dtnext_rules::act5d0::ORIGINAL | dtnext_rules::act5d0::RERUN
                        | "act11d0" | "act5sre" | "act21side" | "act21sre" | "act24side" | "act24sre"
                        | "act19side" | "act19sre"
                        | "act25side" | "act25sre"
                        | "act29side" | "act29sre"
                        | dtnext_rules::act32side::ID
                        | "act36side"
                        | "act42side"
                        | "act42sre"
                        | "act44side"
                        | "act44sre"
                        | "act45side"
                        | "act46side"
                        | "act46sre"
                        | dtnext_rules::act24side::COLLAB_SEQUEL
                        | dtnext_rules::arkodc::ACTIVITY_ID
                        | dtnext_rules::mainline_bp::ID
                        | main_buff::ID
                        | "act54side"
                        | mission_only::ID
                        | dtnext_rules::default_activity::ID
                        | dtnext_rules::act55side::ID
                        | dtnext_rules::interlock::ID
                        | dtnext_rules::multiplay::ID
                        | dtnext_rules::autochess_verify1::ID
                ) || dtnext_rules::halfidle::is_activity(activity_id)
                    || package.is_some_and(|package| {
                        dtnext_rules::boss_rush::is_activity(package, activity_id)
                            || dtnext_rules::mainss::is_activity(package, activity_id)
                            || dtnext_rules::act9d0::is_activity(package, activity_id)
                            || collection::is_activity(package, activity_id)
                            || dtnext_rules::multiplay_v3::is_activity(package, activity_id)
                            || dtnext_rules::multiplay_verify2::is_activity(package, activity_id)
                    })
                {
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
                let bytes = encode(&items, delta.as_bytes());
                let bytes = super::activity_push::attach(&mut player.player, bytes,
                    |path| matches!(path, "act24sideUnlockHuntInfoBook" | "act1halfidleGetItem"))?;
                Ok(ShardReply {
                    bytes: Bytes::from(bytes),
                    gzip: false,
                })
            },
        )
    }
}
