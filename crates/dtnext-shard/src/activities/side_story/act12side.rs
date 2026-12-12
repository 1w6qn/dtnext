use crate::player_ops::side_story::Act12SideCommand;
use dtnext_rules::act12side::{self, Outcome};
use dtnext_rules::item::GrantedItem;
use serde_json::to_vec;

use crate::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act12side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT12SIDE, act12side::refresh)
    }

    pub(crate) fn act12side_command(
        &mut self,
        uid: &str,
        now: i64,
        command: Act12SideCommand,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT12SIDE, "多索雷斯假日内容包不可用", |player, package| {
            let claim_all = matches!(
                &command,
                Act12SideCommand::ClaimMilestone {
                    milestone_id: None,
                    ..
                }
            );
            let outcome = act12side::apply(&mut player.player, package, now, command)?;
            let delta = player.take_delta_part();
            let bytes = match outcome {
                Outcome::FirstReward { settles, coin_got } => {
                    response::activity_try_get_charm_first_reward_body(
                        &to_vec(&settles)?,
                        &encode_items(&coin_got)?,
                        delta.as_bytes(),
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
                    delta.as_bytes(),
                ),
                Outcome::Squad => response::charm_set_squad_body(delta.as_bytes()),
                Outcome::Fog => response::quest_unlock_stage_fog_body(delta.as_bytes()),
                Outcome::Milestone { items, claimed } => {
                    let items = to_vec(&items)?;
                    if claim_all {
                        response::activity_reward_all_milestone_body(
                            &to_vec(&claimed)?,
                            &items,
                            None,
                            delta.as_bytes(),
                        )
                    } else {
                        response::activity_reward_milestone_body(&items, None, delta.as_bytes())
                    }
                }
            };
            Ok(bytes)
        })
    }
}

fn encode_items(items: &[GrantedItem]) -> Result<Vec<u8>, ShardError> {
    let items: Vec<_> = items.iter().map(GrantedItem::to_json).collect();
    to_vec(&items).map_err(ShardError::from)
}
