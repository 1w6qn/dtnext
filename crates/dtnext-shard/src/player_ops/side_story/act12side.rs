use super::Act12SideCommand;
use dtnext_rules::act12side::{self, Outcome};
use dtnext_rules::item::GrantedItem;
use serde_json::to_vec;

use crate::{response, ShardError};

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
            Outcome::FirstReward { settles, coin_got } => {
                response::activity_try_get_charm_first_reward_body(
                    &to_vec(&settles)?,
                    &encode_items(&coin_got)?,
                    player.take_delta_part().as_bytes(),
                )
            }
            Outcome::Recycle {
                settles,
                coin_got,
                items,
            } => response::activity_recycle_charms_body(
                &to_vec(&settles)?,
                &encode_items(&coin_got)?,
                &encode_items(&items)?,
                player.take_delta_part().as_bytes(),
            ),
            Outcome::Squad => response::charm_set_squad_body(player.take_delta_part().as_bytes()),
            Outcome::Fog => response::quest_unlock_stage_fog_body(player.take_delta_part().as_bytes()),
            Outcome::Milestone { items, claimed } => {
                player.milestone_body(claim_all, &claimed, &items, &[])?
            }
        };
        Ok(bytes)
    }
}

fn encode_items(items: &[GrantedItem]) -> Result<Vec<u8>, ShardError> {
    let items: Vec<_> = items.iter().map(GrantedItem::to_json).collect();
    to_vec(&items).map_err(ShardError::from)
}
