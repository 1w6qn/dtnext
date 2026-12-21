use crate::{anyhow_to_shard, persist, PlayerWorker, ShardError, ShardResult, ShardWorker};
use dtnext_data::Package;
use dtnext_rules::mission;

impl ShardWorker {
    /// 周期重置有独立 WAL，确保跨日后的第一个业务事件写入新桶且恢复顺序一致。
    pub(crate) fn prepare_mission_period(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        let Some(package) = self.resources.package.clone() else { return Ok(()) };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !mission::mission_period_due(&mut player.player, &package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_MISSION_PERIOD_REFRESH, |player, _| {
            mission::refresh_mission_period(&mut player.player, &package, now)?;
            Ok(())
        })
    }

    pub(super) fn commit_current_mission_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        missing_package: &'static str,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
    ) -> ShardResult {
        self.commit_event_request(uid, now, operation, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal(missing_package))?;
            mission::refresh_mission_period(&mut player.player, package, now)?;
            action(player, package)
        })
    }
}
