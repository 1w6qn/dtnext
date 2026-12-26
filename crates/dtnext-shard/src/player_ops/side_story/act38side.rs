use dtnext_rules::act38side;

use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act38side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            if let Some(package) = package {
                act38side::refresh(&mut player.player, package, now, None)?;
            }
            dtnext_rules::template_shop::refresh_firework_exchange(&mut player.player)?;
            Ok(())
        })
    }
}
