use dtnext_rules::act24side;
use serde_json::{json, Value};

use super::{persist, response, Act24SideCommand, ShardError, ShardResult, ShardWorker};

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    id: &str,
    tools: &[String],
) -> Result<Option<Vec<u8>>, ShardError> {
    if tools.is_empty() {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|error| ShardError::internal(error.to_string()))?
        .unwrap_or_default();
    messages.extend(tools.iter().map(|tool| {
        json!({
            "path": "act24sideUnlockTool",
            "payload": {"activityId": id, "toolId": tool},
        })
    }));
    serde_json::to_vec(&messages)
        .map(Some)
        .map_err(|error| ShardError::internal(error.to_string()))
}

impl ShardWorker {
    pub(super) fn refresh_act24side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT24SIDE, |player, package| {
            if let Some(package) = package {
                act24side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act24side_command(
        &mut self,
        uid: &str,
        now: i64,
        id: &str,
        command: Act24SideCommand,
    ) -> ShardResult {
        let command = match command {
            Act24SideCommand::BattleStart {
                stage_id,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
            } => {
                return self.quest_battle_start(
                    uid,
                    now,
                    Some(&stage_id),
                    None,
                    use_practice_ticket,
                    &squad,
                    assist_friend.as_deref(),
                    provider_uid.as_deref(),
                    provider_is_friend,
                    None,
                    is_replay,
                    false,
                    None,
                    Some(id),
                    None,
                )
            }
            Act24SideCommand::BattleFinish { data, battle_data } => {
                return self.quest_battle_finish(
                    uid,
                    now,
                    data.as_deref(),
                    Some(id),
                    battle_data.as_ref(),
                    false,
                    false,
                )
            }
            command => command,
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT24SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("狩猎活动内容包不可用"))?;
            let state = &mut player.player;
            let body = match command {
                Act24SideCommand::Eat { meal } => {
                    let status = act24side::eat(state, package, id, now, &meal)?;
                    response::act24side_eat_body(status, player.take_delta_part().as_bytes())
                }
                Act24SideCommand::SetTool { tools } => {
                    act24side::set_tools(state, package, id, now, &tools)?;
                    response::act24side_set_tool_body(player.take_delta_part().as_bytes())
                }
                Act24SideCommand::Alchemy { gacha_box, items } => {
                    let seed = super::training_battle_id(now, uid);
                    let items =
                        act24side::alchemy(state, package, id, now, &gacha_box, &items, &seed)?;
                    let rewards = serde_json::to_vec(&items)
                        .map_err(|error| ShardError::internal(error.to_string()))?;
                    response::act24side_alchemy_body(&rewards, player.take_delta_part().as_bytes())
                }
                Act24SideCommand::GetHuntCollectRewards => {
                    let items = act24side::collect_hunt_rewards(state, package, id, now)?;
                    let rewards = serde_json::to_vec(&items)
                        .map_err(|error| ShardError::internal(error.to_string()))?;
                    response::act24side_get_hunt_collect_rewards_body(
                        &rewards,
                        player.take_delta_part().as_bytes(),
                    )
                }
                Act24SideCommand::BattleStart { .. } | Act24SideCommand::BattleFinish { .. } => {
                    unreachable!()
                }
            };
            Self::tower_bytes(body)
        })
    }
}
