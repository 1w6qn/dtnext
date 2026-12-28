use crate::persist;
use dtnext_contract::response;
use dtnext_rules::mission;

const MISSING_MISSION_REWARDS: &str = "内容包未加载，无法领取任务奖励";
const MISSING_GROUP_REWARDS: &str = "内容包未加载，无法领取任务组奖励";

macro_rules! mission_rewards {
    ($(
        $(#[$doc:meta])* $command:ident { $($arg:ident: $ty:ty),+ }
        [$operation:expr, $missing:expr]
        $rule:ident => $response:ident $(($field:ident))?,
        $event:literal { $($log:tt)+ }
    )+) => {
        player_operation! { |uid, now|
            $(
                $(#[$doc])* $command { $($arg: $ty),+ } [DeferMissions] =>
                    request($operation).commit_events(|player, package| {
                        let package = package.ok_or_else(|| crate::ShardError::internal($missing))?;
                        mission::refresh_mission_period(&mut player.player, package, now)?;
                        player.player.record_rule(stringify!(mission::$rule));
                        let outcome = mission::$rule(&mut player.player, package, now, $(&$arg),+)?;
                        tracing::info!($($log)+, items = outcome.items.len(), changed = outcome.changed, $event);
                        mission_rewards!(@reply player, outcome, $response $(, $field)?)
                    });
            )+
        }
    };
    (@reply $player:ident, $outcome:ident, $response:ident, $field:ident) => {
        $player.json_delta_reply(&$outcome.$field, response::$response)
    };
    (@reply $player:ident, $outcome:ident, $response:ident) => {
        Ok($player.delta_reply(response::$response))
    };
}

mission_rewards! {
    ConfirmMission { mission_id: String }
    [if mission::main_buff::is_mission_id(&mission_id) {
        persist::OP_MAIN_BUFF
    } else {
        persist::OP_CONFIRM_MISSION
    }, MISSING_MISSION_REWARDS]
    confirm_mission => progression_confirm_mission_body, "confirmMission" { mission = %mission_id }

    ConfirmMissionList { mission_ids: Vec<String> }
    [persist::OP_CONFIRM_MISSION_LIST, MISSING_MISSION_REWARDS]
    confirm_mission_list => progression_confirm_mission_list_body(items), "confirmMissionList" { count = mission_ids.len() }

    AutoConfirmMissions { mission_type: String }
    [persist::OP_AUTO_CONFIRM_MISSIONS, MISSING_MISSION_REWARDS]
    auto_confirm_missions => progression_auto_confirm_missions_body(items), "autoConfirmMissions" { mission_type = %mission_type }

    // 任务组回执须包含 MissionGroupRewards.charGet。
    ConfirmMissionGroup { mission_group_id: String }
    [persist::OP_CONFIRM_MISSION_GROUP, MISSING_GROUP_REWARDS]
    confirm_mission_group => progression_confirm_mission_group_body(group_rewards), "confirmMissionGroup" { group = %mission_group_id }

    /// 客户端抓包 R-1786877191677-0085 使用 missionIds。任务与任务组分别按各自的 ID 领取。
    ConfirmMultiGroupMissionList { mission_ids: Vec<String>, mission_group_ids: Vec<String> }
    [persist::OP_CONFIRM_MULTI_GROUP_MISSION_LIST, MISSING_GROUP_REWARDS]
    confirm_multi_group_missions => progression_confirm_multi_group_mission_list_body(reward_items),
    "confirmMultiGroupMissionList" { missions = mission_ids.len(), groups = mission_group_ids.len() }

    ExchangeMissionRewards { target_rewards_id: String }
    [persist::OP_EXCHANGE_MISSION_REWARDS, "内容包未加载，无法兑换任务奖励"]
    exchange_mission_rewards => progression_exchange_mission_rewards_body, "exchangeMissionRewards" { reward = %target_rewards_id }
}
