use super::Act44SideCommand;
use dtnext_rules::act44side::{self, Action};

use crate::response;

activity_operation! {
    Act44Side { activity_id: String, command: Act44SideCommand }
    [OP_ACT44SIDE, "相谈室·御影活动内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let (action, encode): (Action, fn(&[u8]) -> Vec<u8>) = match command {
            Act44SideCommand::StartGame => (Action::Start, response::act44side_start_game_body),
            Act44SideCommand::NextState { state } => {
                (Action::Next(state), response::act44side_next_state_body)
            }
            Act44SideCommand::SelectChoice { index } => (
                Action::Select(index),
                response::act44side_select_choice_body,
            ),
            Act44SideCommand::UseInsight => (Action::Insight, response::act44side_use_insight_body),
        };
        let version = player.player.version();
        act44side::apply(&mut player.player, package, now, activity_id, action)?;
        let delta = if version == player.player.version() {
            player.take_delta_part_with_forced(&[&["activity", "TYPE_ACT44SIDE", activity_id]])
        } else {
            player.take_delta_part()
        };
        Ok(encode(delta.as_bytes()))
    }
}
