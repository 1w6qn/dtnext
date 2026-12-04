use crate::{persist, ShardError, ShardWorker};
use dtnext_rules::act13d5;

impl ShardWorker {
    pub(crate) fn refresh_act13d5(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT13D5, act13d5::refresh)
    }
}
