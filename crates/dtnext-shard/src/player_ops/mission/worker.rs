use crate::*;
use crate::persist::{
    OP_AUTO_CONFIRM_MISSIONS, OP_CONFIRM_MISSION, OP_CONFIRM_MISSION_GROUP, OP_CONFIRM_MISSION_LIST,
    OP_CONFIRM_MULTI_GROUP_MISSION_LIST, OP_EXCHANGE_MISSION_REWARDS,
};

impl ShardWorker {
    /// 周期重置有独立 WAL，确保跨日后的第一个业务事件写入新桶且恢复顺序一致。
    pub(crate) fn prepare_mission_period(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else { return Ok(()) };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !dtnext_rules::mission::mission_period_due(&mut player.player, &package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_MISSION_PERIOD_REFRESH, |player, package| {
            if let Some(package) = package {
                dtnext_rules::mission::refresh_mission_period(&mut player.player, package, now)?;
            }
            Ok(())
        })
    }

    pub(super) fn confirm_mission(&mut self, uid: &str, now: i64, mission_id: &str) -> ShardResult {
        if dtnext_rules::mission::main_buff::is_mission_id(mission_id) {
            return self.commit_current_mission_request(
                uid,
                now,
                persist::OP_MAIN_BUFF,
                |player, package| player.confirm_mission_response(now, mission_id, package),
            );
        }
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MISSION,
            |player, package| player.confirm_mission_response(now, mission_id, package),
        )
    }

    pub(super) fn confirm_mission_list(&mut self, uid: &str, now: i64, mission_ids: &[String]) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MISSION_LIST,
            |player, package| player.confirm_mission_list_response(now, mission_ids, package),
        )
    }

    pub(super) fn auto_confirm_missions(&mut self, uid: &str, now: i64, mission_type: &str) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_AUTO_CONFIRM_MISSIONS,
            |player, package| player.auto_confirm_missions_response(now, mission_type, package),
        )
    }

    pub(super) fn confirm_mission_group(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MISSION_GROUP,
            |player, package| player.confirm_mission_group_response(now, group_id, package),
        )
    }

    pub(super) fn confirm_multi_group_mission_list(
        &mut self,
        uid: &str,
        now: i64,
        mission_ids: &[String],
        group_ids: &[String],
    ) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MULTI_GROUP_MISSION_LIST,
            |player, package| {
                player.confirm_multi_group_mission_list_response(
                    now,
                    mission_ids,
                    group_ids,
                    package,
                )
            },
        )
    }

    pub(super) fn exchange_mission_rewards(&mut self, uid: &str, now: i64, reward_id: &str) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_EXCHANGE_MISSION_REWARDS,
            |player, package| player.exchange_mission_rewards_response(now, reward_id, package),
        )
    }
}
