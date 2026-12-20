use crate::*;
use crate::persist::OP_CONFIRM_MISSION;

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
}
