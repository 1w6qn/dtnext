use crate::{PlayerState, PlayerWorker, RuleError, ShardError, ShardResult, random_battle_id, response};
use serde_json::{Value, to_vec};

mod april_fool;
mod arcade;
pub(crate) mod checkin;
mod halfidle;
mod mission;
mod shop;
pub(crate) mod push;
pub(crate) mod refresh;

pub(crate) fn response_field(body: &Value, activity: &str, field: &str) -> ShardResult<Vec<u8>> {
    let value = body
        .get(field)
        .ok_or_else(|| ShardError::internal(format!("{activity}响应缺少 {field}")))?;
    Ok(to_vec(value)?)
}

impl PlayerWorker {
    pub(crate) fn start_activity_battle(
        &mut self,
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
        start: impl FnOnce(&mut PlayerState, &str) -> Result<(), RuleError>,
    ) -> ShardResult<Vec<u8>> {
        let battle_id = random_battle_id();
        start(&mut self.player, &battle_id)?;
        self.json_delta_body(&battle_id, encode)
    }

    pub(crate) fn milestone_body(
        &mut self,
        claim_all: bool,
        milestones: &[String],
        items: &[Value],
        medals: &[String],
    ) -> ShardResult<Vec<u8>> {
        let items = to_vec(items)?;
        let push = push::encode(push::medal_finish(medals))?;
        let delta = self.take_delta_part();
        Ok(if claim_all {
            response::arcade_activity_reward_all_milestone_body(
                &to_vec(milestones)?, &items, push.as_deref(), delta.as_bytes(),
            )
        } else {
            response::arcade_activity_reward_milestone_body(&items, push.as_deref(), delta.as_bytes())
        })
    }
}
