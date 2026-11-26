use dtnext_rules::act55side::{self, Unlocks};
use serde_json::{json, Value};

use super::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act55side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT55SIDE, |player, package| {
            if let Some(package) = package {
                act55side::refresh(&mut player.player, package, now, None)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn settle_newspaper(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        newspaper_id: &str,
        cards: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT55SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("战时新闻委员会内容包不可用"))?;
            let settlement = act55side::settle(
                &mut player.player,
                package,
                now,
                activity_id,
                newspaper_id,
                cards,
            )?;
            let rewards = serde_json::to_vec(&settlement.rewards).map_err(json_error)?;
            let push = with_unlock_push(None, &settlement.unlocks)?;
            let delta = player.take_delta_part();
            Self::tower_bytes(response::act55side_settle_game_body(
                &rewards,
                settlement.score,
                settlement.prev_state,
                settlement.prev_score,
                push.as_deref(),
                delta.as_bytes(),
            ))
        })
    }
}

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    unlocks: &Unlocks,
) -> Result<Option<Vec<u8>>, ShardError> {
    if !unlocks.outer && unlocks.papers.is_empty() {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    let act_id = &unlocks.activity_id;
    if unlocks.outer {
        messages.push(json!({"path":"act55sideOuterOpen","payload":{"actId":act_id}}));
    }
    for paper in &unlocks.papers {
        messages.push(json!({
            "path": "act55sideUnlockNewspaper",
            "payload": {"actId": act_id, "newspaperId": paper}
        }));
    }
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
