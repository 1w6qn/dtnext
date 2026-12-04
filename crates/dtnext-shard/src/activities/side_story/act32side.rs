use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act32side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self.resources.package.as_deref()
            .is_some_and(|package| dtnext_rules::act32side::rewarding(package, now))
        {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_ACT32SIDE, dtnext_rules::act32side::refresh)
    }
}
