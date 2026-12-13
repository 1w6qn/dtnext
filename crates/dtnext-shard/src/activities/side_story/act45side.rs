use dtnext_rules::act45side::{self, Action};

use crate::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act45side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self
            .resources
            .package
            .as_deref()
            .is_some_and(|package| act45side::active(package, now, true))
        {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_ACT45SIDE, |state, package, now| {
            act45side::refresh_for_sync(state, package, now)?;
            dtnext_rules::mission::refresh_act45side_missions(state, package, now)
        })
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
                    &Self::granted_items_json(&rewards)?,
                    delta.as_bytes(),
                ),
            };
            crate::activities::push::attach(&mut player.player, body, |path| {
                matches!(path, "act45sideUnlockPlatform" | "act45sideUnlockChar")
            })
        })
    }
}
