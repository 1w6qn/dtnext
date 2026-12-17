use crate::*;
use crate::persist::{
    OP_CAMPAIGN_BATTLE_SWEEP, OP_CAMPAIGN_BREAK_REWARD, OP_CAMPAIGN_EX_MISSION_REWARD,
};

impl ShardWorker {
    pub(super) fn campaign_break_reward(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        index_list: &[i64],
    ) -> ShardResult {
        self.commit_campaign_request(
            uid,
            now,
            OP_CAMPAIGN_BREAK_REWARD,
            "内容包未加载，无法处理剿灭奖励请求",
            |player, package| {
                let outcome = dtnext_rules::break_reward(
                    &mut player.player, package, now, stage_id, index_list,
                )?;
                let items = Self::granted_items_json(&outcome.items)?;
                let part = player.take_delta_part();
                tracing::info!(
                    stage_id, fee_add = outcome.fee_add, items = outcome.items.len(),
                    all_claimed = outcome.all_claimed, "getBreakReward"
                );
                let body = response::get_break_reward_body(outcome.fee_add, &items, part.as_bytes());
                Ok((true, body))
            },
        )
    }

    pub(super) fn campaign_ex_mission_reward(&mut self, uid: &str, now: i64, mission_id: &str) -> ShardResult {
        self.commit_campaign_request(
            uid,
            now,
            OP_CAMPAIGN_EX_MISSION_REWARD,
            "内容包未加载，无法处理剿灭委托请求",
            |player, package| {
                let fee_add = dtnext_rules::ex_mission_reward(&mut player.player, package, now, mission_id)?;
                let part = player.take_delta_part();
                tracing::info!(mission_id, fee_add, "getExMissionReward");
                Ok((true, response::get_ex_mission_reward_body(fee_add, part.as_bytes())))
            },
        )
    }

    pub(super) fn campaign_battle_sweep(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        item_id: &str,
        inst_id: Option<i64>,
    ) -> ShardResult {
        self.commit_campaign_request(
            uid,
            now,
            OP_CAMPAIGN_BATTLE_SWEEP,
            "内容包未加载，无法处理剿灭扫荡请求",
            |player, package| {
                let outcome = dtnext_rules::battle_sweep(
                    &mut player.player, package, now, stage_id, item_id, inst_id,
                )?;
                let diamonds = Self::granted_items_json(&outcome.diamond_rewards)?;
                let rewards = Self::granted_items_json(&outcome.rewards)?;
                let part = player.take_delta_part();
                tracing::info!(
                    stage_id, item_id, result = outcome.result,
                    before = outcome.current_fee_before, after = outcome.current_fee_after, "battleSweep"
                );
                let body = response::battle_sweep_body(
                    outcome.result, outcome.ap_return, &rewards, b"[]", b"[]", b"[]", b"[]",
                    &diamonds, outcome.current_fee_before, outcome.current_fee_after,
                    b"[]", b"[]", b"[]", part.as_bytes(),
                );
                Ok((outcome.result == 0, body))
            },
        )
    }
}
