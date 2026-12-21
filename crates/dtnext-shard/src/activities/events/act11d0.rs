use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_wolumonde(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_open_activity(
            uid, now, persist::OP_WOLUMONDE_REFRESH,
            dtnext_rules::act11d0::missions_available,
            dtnext_rules::mission::refresh_wolumonde,
        )
    }
}
