use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act5d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid,
            now,
            persist::OP_ACT5D0,
            |state, package, now| {
                dtnext_rules::act5d0::edition_at(package, now, true).is_some()
                    || dtnext_rules::act5d0::retro_open(state)
            },
            dtnext_rules::act5d0::refresh,
        )
    }
}
