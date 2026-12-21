use dtnext_rules::act45side::{self, Action};

use crate::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act45side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_open_activity(
            uid, now, persist::OP_ACT45SIDE,
            |package, now| act45side::active(package, now, true),
            |state, package, now| {
                act45side::refresh_for_sync(state, package, now)?;
                dtnext_rules::mission::refresh_act45side_missions(state, package, now)
            },
        )
    }

    pub(crate) fn act45side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        action: Action,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT45SIDE, "无忧梦呓活动内容包不可用", |player, package| {
            let rewards = act45side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let body = match action {
                Action::ConfirmChar => response::act45side_confirm_char_body(delta.as_bytes()),
                Action::ConfirmMail => response::act45side_confirm_mail_body(
                    &serde_json::to_vec(&rewards)?,
                    delta.as_bytes(),
                ),
            };
            Ok(body)
        })
    }
}
