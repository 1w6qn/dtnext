use dtnext_rules::act54side;

use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act54side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let resources = self.resources.clone();
        let Some(config) = resources
            .act54side
            .as_ref()
            .filter(|config| config.rewarding(now))
        else {
            return Ok(());
        };
        self.commit_activity_refresh(uid, now, persist::OP_ACT54SIDE, |state, package, now| {
            act54side::refresh_compiled(state, package, now, None, config)
        })
    }
}
