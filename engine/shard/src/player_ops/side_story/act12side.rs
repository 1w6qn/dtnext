use super::Act12SideCommand;
use dtnext_rules::act12side::{self, Outcome};
use crate::response;

activity_operation! {
    impl Act12SideCommand
    [OP_ACT12SIDE, "多索雷斯假日内容包不可用"] |player, package, uid, now, command| {
        let claim_all = matches!(
            &command,
            Act12SideCommand::ClaimMilestone {
                milestone_id: None,
                ..
            }
        );
        let outcome = act12side::apply(&mut player.player, package, now, command)?;
        let bytes = match outcome {
            Outcome::Fog => response::progression_quest_unlock_stage_fog_body(player.take_delta_part().as_bytes()),
            Outcome::Milestone { items, claimed } => {
                player.milestone_body(claim_all, &claimed, &items, &[])?
            }
        };
        Ok(bytes)
    }
}
