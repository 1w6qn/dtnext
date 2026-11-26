use dtnext_rules::act21side::{self, Command};
use dtnext_state::PlayerState;

use super::{ShardError, ShardResult, ShardWorker, anyhow_to_shard, persist, response};

impl ShardWorker {
    pub(super) fn append_act21side_battle(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        prepared: &mut PlayerState,
    ) -> Result<(), ShardError> {
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?;
        let player = self.players.get_mut(uid).expect("prepared battle player");
        let partitions = persist::changed_partitions(&mut player.player, prepared);
        if !partitions.is_empty() {
            let payload = serde_json::to_vec(&serde_json::json!({
                "operation": operation,
                "partitions": partitions,
            }))
            .map_err(|error| ShardError::internal(error.to_string()))?;
            store
                .append_checked(now, uid, persist::OP_USER_COMMIT_V2, &payload)
                .map_err(anyhow_to_shard)?;
        }
        Ok(())
    }

    pub(super) fn refresh_act21side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT21SIDE, |player, package| {
            if let Some(package) = package {
                act21side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act21side_command(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        command: Command,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT21SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("叙拉古人内容包不可用"))?;
            let delta_body: Option<fn(&[u8]) -> Vec<u8>> = match &command {
                Command::AvgItemCardGain { .. } => {
                    Some(response::siracusa_map_avg_item_card_gain_body)
                }
                Command::AvgOptionSelect { .. } => {
                    Some(response::siracusa_map_avg_option_select_body)
                }
                Command::AvgTaskFinish { .. } => Some(response::siracusa_map_avg_task_finish_body),
                Command::CardSelect { .. } => Some(response::siracusa_map_card_select_body),
                Command::OperaCommentLike { .. } => {
                    Some(response::siracusa_map_opera_comment_like_body)
                }
                Command::TaskRingGainReward { .. } => None,
            };
            let items = act21side::execute(&mut player.player, package, now, group_id, command)?;
            let delta = player.take_delta_part();
            let bytes = if let Some(encode) = delta_body {
                encode(delta.as_bytes())
            } else {
                let items = serde_json::to_vec(&items)
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                response::siracusa_map_task_ring_gain_reward_body(&items, delta.as_bytes())
            };
            Self::tower_bytes(bytes)
        })
    }
}
