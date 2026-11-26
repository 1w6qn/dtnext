use dtnext_rules::act27side::{self, Action};
use serde_json::Value;

use super::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act27side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self
            .resources
            .package
            .as_deref()
            .and_then(|package| act27side::reward_edition(package, now))
            .is_none()
        {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_ACT27SIDE, |player, package| {
            if let Some(package) = package {
                act27side::refresh(&mut player.player, package, now, None)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act27side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Action,
    ) -> ShardResult {
        let encode: Option<fn(&[u8]) -> Vec<u8>> = match command {
            Action::NextDay => Some(response::act27side_next_day_body),
            Action::Start => Some(response::act27side_sale_start_body),
            Action::InquirePurchase { .. } => Some(response::act27side_inquire_purchase_body),
            Action::Purchase { .. } => Some(response::act27side_purchase_body),
            Action::InquireSell => Some(response::act27side_inquire_sell_body),
            Action::Sell { .. } => Some(response::act27side_sell_body),
            Action::Settle => None,
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT27SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("火山旅梦内容包不可用"))?;
            let settlement =
                act27side::apply(&mut player.player, package, now, activity_id, command)?;
            let delta = player.take_delta_part();
            let body = if let Some(settlement) = settlement {
                let rewards = serde_json::to_vec(&settlement.rewards).map_err(json_error)?;
                response::act27side_sale_settle_body(
                    settlement.point_prev,
                    &rewards,
                    delta.as_bytes(),
                )
            } else {
                encode.expect("营业结算必须返回奖励回执")(delta.as_bytes())
            };
            Self::tower_bytes(body)
        })
    }
}

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    unlocks: Vec<Value>,
) -> Result<Option<Vec<u8>>, ShardError> {
    if unlocks.is_empty() {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    messages.extend(unlocks);
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
