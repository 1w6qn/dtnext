use super::{Package, PlayerState, RuleError, ShardError, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_sidestory<T>(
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
}
