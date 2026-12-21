use dtnext_rules::act13side::{self, Action};
use crate::activities::response_field;

use crate::response;

enum ResponseShape {
    Delta(fn(&[u8]) -> Vec<u8>),
    Daily,
    Long,
    Group,
}

activity_operation! {
    Act13Side { activity_id: String, action: Action }
    [OP_ACT13SIDE, "长夜临光内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let shape = match &action {
            Action::Search { .. } => {
                ResponseShape::Delta(response::act13side_daily_mission_random_body)
            }
            Action::Accept { .. } => {
                ResponseShape::Delta(response::act13side_daily_mission_accept_body)
            }
            Action::Cancel { .. } => {
                ResponseShape::Delta(response::act13side_daily_mission_cancel_body)
            }
            Action::Replace { .. } => {
                ResponseShape::Delta(response::act13side_daily_mission_replace_body)
            }
            Action::ClearFlag { .. } => ResponseShape::Delta(response::act13side_clear_flag_body),
            Action::CommitDaily { .. } => ResponseShape::Daily,
            Action::CommitLong { .. } => ResponseShape::Long,
            Action::CommitGroup { .. } => ResponseShape::Group,
        };
        let outcome = act13side::apply(&mut player.player, package, now, activity_id, action)?;
        let delta = player.take_delta_part();
        let delta = delta.as_bytes();
        let field = |key: &str| response_field(&outcome, "长夜临光", key);
        let bytes = match shape {
            ResponseShape::Delta(encode) => encode(delta),
            ResponseShape::Daily => response::act13side_daily_mission_commit_body(
                &field("items")?,
                &field("prestige")?,
                &field("random")?,
                delta,
            ),
            ResponseShape::Long => response::act13side_long_mission_commit_body(
                &field("items")?,
                &field("prestige")?,
                delta,
            ),
            ResponseShape::Group => response::act13side_long_mission_commit_batch_body(
                &field("items")?,
                &field("prestige")?,
                &field("each")?,
                delta,
            ),
        };
        Ok(bytes)
    }
}
