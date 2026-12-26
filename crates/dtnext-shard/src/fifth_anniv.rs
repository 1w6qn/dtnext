use dtnext_rules::fifth_anniv;

use super::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_fifth_anniv(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid, now, persist::OP_FIFTH_ANNIV, fifth_anniv::needs_refresh, fifth_anniv::refresh,
        )
    }
}
