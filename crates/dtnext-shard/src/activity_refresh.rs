//! 活动入口各自决定刷新时机；分片在候选态运行规则，检查式提交后才发布。

use super::{Package, PlayerState, RuleError, ShardError, ShardWorker, anyhow_to_shard};

impl ShardWorker {
    pub(super) fn commit_activity_refresh<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, operation, |player, package| {
            if let Some(package) = package {
                refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn refresh_activity_if_needed<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        needs_refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> bool,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if !needs_refresh(state, &package, now) {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, operation, refresh)
    }
}
