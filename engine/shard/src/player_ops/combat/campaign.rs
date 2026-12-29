use crate::*;
use crate::persist::{
    OP_CAMPAIGN_BATTLE_SWEEP, OP_CAMPAIGN_BREAK_REWARD, OP_CAMPAIGN_EX_MISSION_REWARD,
};

player_operation! { |uid, now|
    CampaignBreakReward { stage_id: String, index_list: Vec<i64> } [Ordinary] =>
        request(OP_CAMPAIGN_BREAK_REWARD).commit_package("内容包未加载，无法处理剿灭奖励请求", |player, package| {
            let outcome = dtnext_rules::break_reward(
                &mut player.player, package, now, &stage_id, &index_list,
            )?;
            let items = serde_json::to_vec(&outcome.items)?;
            let part = player.take_delta_part();
            operation_info!(worker(campaign),
                stage_id, fee_add = outcome.fee_add, items = outcome.items.len(),
                all_claimed = outcome.all_claimed, "getBreakReward"
            );
            Ok(response::progression_get_break_reward_body(outcome.fee_add, &items, part.as_bytes()))
        });
    CampaignExMissionReward { mission_id: String } [Ordinary] =>
        request(OP_CAMPAIGN_EX_MISSION_REWARD).commit_package("内容包未加载，无法处理剿灭委托请求", |player, package| {
            let fee_add = dtnext_rules::ex_mission_reward(&mut player.player, package, now, &mission_id)?;
            let part = player.take_delta_part();
            operation_info!(worker(campaign), mission_id, fee_add, "getExMissionReward");
            Ok(response::progression_get_ex_mission_reward_body(fee_add, part.as_bytes()))
        });
    CampaignBattleSweep { stage_id: String, item_id: String, inst_id: Option<i64> } [Ordinary] =>
        request(OP_CAMPAIGN_BATTLE_SWEEP).commit_package("内容包未加载，无法处理剿灭扫荡请求", |player, package| {
            let outcome = dtnext_rules::battle_sweep(
                &mut player.player, package, now, &stage_id, &item_id, inst_id,
            )?;
            let diamonds = serde_json::to_vec(&outcome.diamond_rewards)?;
            let rewards = serde_json::to_vec(&outcome.rewards)?;
            let part = player.take_delta_part();
            operation_info!(worker(campaign),
                stage_id, item_id, result = outcome.result,
                before = outcome.current_fee_before, after = outcome.current_fee_after, "battleSweep"
            );
            Ok(response::combat_battle_sweep_body(
                outcome.result,
                outcome.ap_return,
                &rewards,
                &diamonds,
                outcome.current_fee_before,
                outcome.current_fee_after,
                part.as_bytes(),
            ))
        });
}

player_operation! { |uid, now|
    CampaignV2BattleStart {
        stage_id: Option<String>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
    } [Ordinary] =>
        campaign_v2_battle_start(
            stage_id.as_deref(),
            start_ts,
            use_practice_ticket,
            &squad,
            assist_friend.as_deref(),
            provider_uid.as_deref(),
            provider_is_friend,
            is_replay,
        );
    CampaignV2BattleFinish { data: Option<String> } [Ordinary] => campaign_v2_battle_finish(data.as_deref());
}
