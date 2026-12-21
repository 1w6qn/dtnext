mod worker;

use crate::persist;
use dtnext_contract::response;
use dtnext_rules::mission;

const MISSING_MISSION_REWARDS: &str = "内容包未加载，无法领取任务奖励";
const MISSING_GROUP_REWARDS: &str = "内容包未加载，无法领取任务组奖励";

player_operation! {
    ConfirmMission { mission_id: String }
    [SocialOnly] |worker, uid, now| {
        let op = if mission::main_buff::is_mission_id(&mission_id) {
            persist::OP_MAIN_BUFF
        } else {
            persist::OP_CONFIRM_MISSION
        };
        worker.commit_current_mission_request(uid, now, op, MISSING_MISSION_REWARDS, |player, package| {
            let outcome = mission::confirm_mission(&mut player.player, package, now, &mission_id)?;
            tracing::info!(
                mission = %mission_id, items = outcome.items.len(), changed = outcome.changed,
                "confirmMission"
            );
            Ok(player.delta_reply(response::confirm_mission_body))
        })
    }
}

player_operation! {
    ConfirmMissionList { mission_ids: Vec<String> }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(
            uid, now, persist::OP_CONFIRM_MISSION_LIST, MISSING_MISSION_REWARDS,
            |player, package| {
                let outcome = mission::confirm_mission_list(&mut player.player, package, now, &mission_ids)?;
                tracing::info!(
                    count = mission_ids.len(), items = outcome.items.len(), changed = outcome.changed,
                    "confirmMissionList"
                );
                player.json_delta_reply(&outcome.items, response::confirm_mission_list_body)
            },
        )
}

player_operation! {
    AutoConfirmMissions { mission_type: String }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(
            uid, now, persist::OP_AUTO_CONFIRM_MISSIONS, MISSING_MISSION_REWARDS,
            |player, package| {
                let outcome = mission::auto_confirm_missions(&mut player.player, package, now, &mission_type)?;
                tracing::info!(
                    mission_type = %mission_type, items = outcome.items.len(), changed = outcome.changed,
                    "autoConfirmMissions"
                );
                player.json_delta_reply(&outcome.items, response::auto_confirm_missions_body)
            },
        )
}

player_operation! {
    ConfirmMissionGroup { mission_group_id: String }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(
            uid, now, persist::OP_CONFIRM_MISSION_GROUP, MISSING_GROUP_REWARDS,
            |player, package| {
                let outcome = mission::confirm_mission_group(&mut player.player, package, now, &mission_group_id)?;
                tracing::info!(
                    group = %mission_group_id, items = outcome.items.len(), changed = outcome.changed,
                    "confirmMissionGroup"
                );
                // 任务组回执须包含 MissionGroupRewards.charGet。
                player.json_delta_reply(&outcome.group_rewards, response::confirm_mission_group_body)
            },
        )
}

player_operation! {
    /// 客户端抓包 R-1786877191677-0085 使用 missionIds。任务与任务组分别按各自的 ID 领取。
    ConfirmMultiGroupMissionList { mission_ids: Vec<String>, mission_group_ids: Vec<String> }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(
            uid, now, persist::OP_CONFIRM_MULTI_GROUP_MISSION_LIST, MISSING_GROUP_REWARDS,
            |player, package| {
                let outcome = mission::confirm_multi_group_missions(
                    &mut player.player, package, now, &mission_ids, &mission_group_ids,
                )?;
                tracing::info!(
                    missions = mission_ids.len(), groups = mission_group_ids.len(),
                    items = outcome.items.len(), changed = outcome.changed,
                    "confirmMultiGroupMissionList"
                );
                player.json_delta_reply(&outcome.reward_items, response::confirm_multi_group_mission_list_body)
            },
        )
}

player_operation! {
    ExchangeMissionRewards { target_rewards_id: String }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(
            uid, now, persist::OP_EXCHANGE_MISSION_REWARDS, "内容包未加载，无法兑换任务奖励",
            |player, package| {
                let outcome = mission::exchange_mission_rewards(&mut player.player, package, now, &target_rewards_id)?;
                tracing::info!(
                    reward = %target_rewards_id, items = outcome.items.len(), changed = outcome.changed,
                    "exchangeMissionRewards"
                );
                Ok(player.delta_reply(response::exchange_mission_rewards_body))
            },
        )
}
