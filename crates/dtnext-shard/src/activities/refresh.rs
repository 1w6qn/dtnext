//! 活动入口各自决定刷新时机；分片在候选态运行规则，检查式提交后才发布。

use crate::{anyhow_to_shard, Package, PlayerState, RuleError, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn commit_activity_refresh<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        self.refresh_open_activity(uid, now, operation, |_, _| true, refresh)
    }

    pub(crate) fn refresh_open_activity<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        is_open: impl FnOnce(&Package, i64) -> bool,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        let Some(package) = self
            .resources
            .package
            .as_ref()
            .filter(|p| is_open(p, now))
            .cloned()
        else {
            return Ok(());
        };
        self.commit_loaded_refresh(uid, now, operation, &package, refresh)
    }

    pub(crate) fn refresh_activity_if_needed<T>(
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
        self.commit_loaded_refresh(uid, now, operation, &package, refresh)
    }

    fn commit_loaded_refresh<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        package: &Package,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, operation, |player, _| {
            refresh(&mut player.player, package, now)?;
            Ok(())
        })
    }
}
