use dtnext_rules::act13side::{self, Action};
use serde_json::Value;

use super::{persist, response, ShardError, ShardResult, ShardWorker};

enum ResponseShape {
    Delta(fn(&[u8]) -> Vec<u8>),
    Daily,
    Long,
    Group,
}

impl ShardWorker {
    pub(super) fn refresh_act13side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT13SIDE, |player, package| {
            if let Some(package) = package {
                act13side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act13side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        action: Action,
    ) -> ShardResult {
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
        self.commit_user_request_checked(uid, now, persist::OP_ACT13SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("长夜临光内容包不可用"))?;
            let outcome = act13side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let bytes = match shape {
                ResponseShape::Delta(encode) => encode(delta),
                ResponseShape::Daily => response::act13side_daily_mission_commit_body(
                    &response_field(&outcome, "items")?,
                    &response_field(&outcome, "prestige")?,
                    &response_field(&outcome, "random")?,
                    delta,
                ),
                ResponseShape::Long => response::act13side_long_mission_commit_body(
                    &response_field(&outcome, "items")?,
                    &response_field(&outcome, "prestige")?,
                    delta,
                ),
                ResponseShape::Group => response::act13side_long_mission_commit_batch_body(
                    &response_field(&outcome, "items")?,
                    &response_field(&outcome, "prestige")?,
                    &response_field(&outcome, "each")?,
                    delta,
                ),
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn response_field(outcome: &Value, field: &str) -> Result<Vec<u8>, ShardError> {
    let value = outcome
        .get(field)
        .ok_or_else(|| ShardError::internal(format!("长夜临光响应缺少 {field}")))?;
    serde_json::to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}
