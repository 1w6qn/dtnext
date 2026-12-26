use dtnext_rules::act45side;

use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act45side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_open_activity(
            uid,
            now,
            persist::OP_ACT45SIDE,
            |package, now| act45side::active(package, now, true),
            |state, package, now| {
                act45side::refresh_for_sync(state, package, now)?;
                dtnext_rules::mission::refresh_act45side_missions(state, package, now)
            },
        )
    }
}
