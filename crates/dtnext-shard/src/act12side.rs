use dtnext_rules::act12side::{self, Outcome};
use dtnext_rules::item::GrantedItem;
use serde_json::to_vec;

use super::{persist, response, Act12SideCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act12side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT12SIDE, |player, package| {
            if let Some(package) = package {
                act12side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act12side_command(
        &mut self,
        uid: &str,
        now: i64,
        command: Act12SideCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT12SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("多索雷斯假日内容包不可用"))?;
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
                        &to_vec(&settles).map_err(json_error)?,
                        &encode_items(&coin_got)?,
                        delta.as_bytes(),
                    )
                }
                Outcome::Recycle {
                    settles,
                    coin_got,
                    items,
                } => response::activity_recycle_charms_body(
                    &to_vec(&settles).map_err(json_error)?,
                    &encode_items(&coin_got)?,
                    &encode_items(&items)?,
                    delta.as_bytes(),
                ),
                Outcome::Squad => response::charm_set_squad_body(delta.as_bytes()),
                Outcome::Fog => response::quest_unlock_stage_fog_body(delta.as_bytes()),
                Outcome::Milestone { items, claimed } => {
                    let items = to_vec(&items).map_err(json_error)?;
                    if claim_all {
                        response::activity_reward_all_milestone_body(
                            &to_vec(&claimed).map_err(json_error)?,
                            &items,
                            None,
                            delta.as_bytes(),
                        )
                    } else {
                        response::activity_reward_milestone_body(&items, None, delta.as_bytes())
                    }
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn encode_items(items: &[GrantedItem]) -> Result<Vec<u8>, ShardError> {
    let items: Vec<_> = items.iter().map(GrantedItem::to_json).collect();
    to_vec(&items).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
