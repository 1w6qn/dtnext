use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_wolumonde(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self.resources.package.as_deref().is_some_and(|package| {
            dtnext_rules::act11d0::missions_available(package, now)
        }) {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_WOLUMONDE_REFRESH, dtnext_rules::mission::refresh_wolumonde)
    }
}
