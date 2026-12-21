use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act32side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_open_activity(
            uid, now, persist::OP_ACT32SIDE,
            dtnext_rules::act32side::rewarding,
            dtnext_rules::act32side::refresh,
        )
    }
}
