use dtnext_rules::act21side::{self, Command};

use super::{ShardError, ShardResult, ShardWorker, persist, response};

impl ShardWorker {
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
            Self::tower_bytes(super::activity_push::attach(&mut player.player, bytes,
                |path| path.starts_with("siracusaMap"))?)
        })
    }
}
