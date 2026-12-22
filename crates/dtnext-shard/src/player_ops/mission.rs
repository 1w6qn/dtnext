mod worker {
    use crate::{anyhow_to_shard, persist, PlayerWorker, ShardError, ShardResult, ShardWorker};
    use dtnext_data::Package;
    use dtnext_rules::mission;

    impl ShardWorker {
        /// 周期重置有独立 WAL，确保跨日后的第一个业务事件写入新桶且恢复顺序一致。
        pub(crate) fn prepare_mission_period(&mut self, uid: &str, now: i64) -> ShardResult<()> {
            let Some(package) = self.resources.package.clone() else {
                return Ok(());
            };
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            if !mission::mission_period_due(&mut player.player, &package, now) {
                return Ok(());
            }
            self.commit_user_request_checked(
                uid,
                now,
                persist::OP_MISSION_PERIOD_REFRESH,
                |player, _| {
                    mission::refresh_mission_period(&mut player.player, &package, now)?;
                    Ok(())
                },
            )
        }

        pub(super) fn commit_current_mission_request(
            &mut self,
            uid: &str,
            now: i64,
            operation: u16,
            missing_package: &'static str,
            action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
        ) -> ShardResult {
            self.commit_event_request(uid, now, operation, |player, package| {
                let package = package.ok_or_else(|| ShardError::internal(missing_package))?;
                mission::refresh_mission_period(&mut player.player, package, now)?;
                action(player, package)
            })
        }
    }
}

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
                $(#[$doc])* $command { $($arg: $ty),+ } [SocialOnly] =>
                    commit_current_mission_request($operation, $missing, |player, package| {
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
    confirm_mission => confirm_mission_body, "confirmMission" { mission = %mission_id }

    ConfirmMissionList { mission_ids: Vec<String> }
    [persist::OP_CONFIRM_MISSION_LIST, MISSING_MISSION_REWARDS]
    confirm_mission_list => confirm_mission_list_body(items), "confirmMissionList" { count = mission_ids.len() }

    AutoConfirmMissions { mission_type: String }
    [persist::OP_AUTO_CONFIRM_MISSIONS, MISSING_MISSION_REWARDS]
    auto_confirm_missions => auto_confirm_missions_body(items), "autoConfirmMissions" { mission_type = %mission_type }

    // 任务组回执须包含 MissionGroupRewards.charGet。
    ConfirmMissionGroup { mission_group_id: String }
    [persist::OP_CONFIRM_MISSION_GROUP, MISSING_GROUP_REWARDS]
    confirm_mission_group => confirm_mission_group_body(group_rewards), "confirmMissionGroup" { group = %mission_group_id }

    /// 客户端抓包 R-1786877191677-0085 使用 missionIds。任务与任务组分别按各自的 ID 领取。
    ConfirmMultiGroupMissionList { mission_ids: Vec<String>, mission_group_ids: Vec<String> }
    [persist::OP_CONFIRM_MULTI_GROUP_MISSION_LIST, MISSING_GROUP_REWARDS]
    confirm_multi_group_missions => confirm_multi_group_mission_list_body(reward_items),
    "confirmMultiGroupMissionList" { missions = mission_ids.len(), groups = mission_group_ids.len() }

    ExchangeMissionRewards { target_rewards_id: String }
    [persist::OP_EXCHANGE_MISSION_REWARDS, "内容包未加载，无法兑换任务奖励"]
    exchange_mission_rewards => exchange_mission_rewards_body, "exchangeMissionRewards" { reward = %target_rewards_id }
}
