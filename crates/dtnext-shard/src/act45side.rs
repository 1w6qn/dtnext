use dtnext_rules::act45side::{self, Action};

use super::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act45side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self
            .resources
            .package
            .as_deref()
            .is_some_and(|package| act45side::active(package, now, true))
        {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_ACT45SIDE, |player, package| {
            if let Some(package) = package {
                act45side::refresh(&mut player.player, package, now)?;
                dtnext_rules::mission::refresh_act45side_missions(
                    &mut player.player,
                    package,
                    now,
                )?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act45side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        action: Action,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT45SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("无忧梦呓活动内容包不可用"))?;
            let rewards = act45side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let body = match action {
                Action::ConfirmChar => response::act45side_confirm_char_body(delta.as_bytes()),
                Action::ConfirmMail => response::act45side_confirm_mail_body(
                    &Self::granted_items_json(&rewards)?,
                    delta.as_bytes(),
                ),
            };
            Self::tower_bytes(body)
        })
    }
}
