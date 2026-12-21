use dtnext_rules::act55side::{self, Unlocks};
use serde_json::{Value, json};

use crate::{ShardResult, ShardWorker, persist, response};

impl ShardWorker {
    pub(crate) fn settle_newspaper(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        newspaper_id: &str,
        cards: &[String],
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT55SIDE, "战时新闻委员会内容包不可用", |player, package| {
            let settlement = act55side::settle(
                &mut player.player,
                package,
                now,
                activity_id,
                newspaper_id,
                cards,
            )?;
            let rewards = serde_json::to_vec(&settlement.rewards)?;
            let push = crate::activities::push::encode(unlock_messages(&settlement.unlocks))?;
            let delta = player.take_delta_part();
            Ok(response::act55side_settle_game_body(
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

pub(crate) fn unlock_messages(unlocks: &Unlocks) -> impl Iterator<Item = Value> + '_ {
    let id = &unlocks.activity_id;
    let open = unlocks.outer.then(|| json!({"path": "act55sideOuterOpen", "payload": {"actId": id}}));
    open.into_iter().chain(unlocks.papers.iter().map(move |paper| json!({
        "path": "act55sideUnlockNewspaper",
        "payload": {"actId": id, "newspaperId": paper},
    })))
}
