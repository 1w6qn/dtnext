use dtnext_contract::{request, response};
use dtnext_rules::act45side::{self, Action, Command};
use dtnext_shard::player_ops::side_story::ACT45SIDE_UPDATE;
use dtnext_shard::PlayerUpdate;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;

crate::bindings::player_commands! {
    confirm_char(req: request::Act45SideConfirmCharRequest) =>
        PlayerUpdate::new(ACT45SIDE_UPDATE, act45side::apply, |_, delta| {
            Ok(response::act45side_confirm_char_body(delta))
        }).bind(Command { activity_id: req.activity_id, action: Action::ConfirmChar });
    confirm_mail(req: request::Act45SideConfirmMailRequest) =>
        PlayerUpdate::new(ACT45SIDE_UPDATE, act45side::apply, |rewards, delta| {
            Ok(response::act45side_confirm_mail_body(&serde_json::to_vec(&rewards)?, delta))
        }).bind(Command { activity_id: req.activity_id, action: Action::ConfirmMail });
}
