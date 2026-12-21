use crate::{PlayerWorker, ShardError, ShardResult, response};
use serde_json::{Value, to_vec};

pub(crate) mod checkin;
mod default_activity;
mod events;
mod mission;
pub(crate) mod push;
mod refresh;
pub(crate) mod side_story;

pub(crate) fn response_field(body: &Value, activity: &str, field: &str) -> ShardResult<Vec<u8>> {
    let value = body
        .get(field)
        .ok_or_else(|| ShardError::internal(format!("{activity}响应缺少 {field}")))?;
    Ok(to_vec(value)?)
}

impl PlayerWorker {
    pub(crate) fn milestone_body(
        &mut self,
        claim_all: bool,
        milestones: &[String],
        items: &[Value],
        medals: &[String],
    ) -> ShardResult<Vec<u8>> {
        let items = to_vec(items)?;
        let push = push::append_encoded(None, push::medal_finish(medals))?;
        let delta = self.take_delta_part();
        Ok(if claim_all {
            response::activity_reward_all_milestone_body(
                &to_vec(milestones)?, &items, push.as_deref(), delta.as_bytes(),
            )
        } else {
            response::activity_reward_milestone_body(&items, push.as_deref(), delta.as_bytes())
        })
    }
}
