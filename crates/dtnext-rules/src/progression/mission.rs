mod special_missions;
pub use special_missions::{main_buff, mission_only};

mod coop_claims;
use coop_claims::{interlock, multiplay, multiplay_v3};

use super::mission_progress::{
    self as common, MissionRules, evaluate_value, power_ids_of, special_operator_mission,
};
pub(crate) use super::mission_progress::{
    CheckedMissions, owned_special_operators, special_training_completed,
};
pub use super::mission_progress::{
    mission_period_due, on_char_upgrade, on_cost_ap, on_diy_comfort, on_evolve_char,
    on_gain_team_char, on_set_assist_char_list, refresh_mission_period, sync_sub_missions,
};
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER};
use dtnext_rules_core::mission::{
    ACTIVITY_MISSION_TYPE, ACTIVITY_TABLE, SPECIAL_OPERATOR_MISSION_TYPE, MissionProgress,
    activity_group, activity_mission, activity_missions, advance_collection_branch,
    battle_stat_count, binary_progress, claimable_progress, complete_rewardless_activity_group,
    conditions_met, group_unlocked, int_or, mission_node, param_at, saved_value, state_of,
    state_path, write_mission_node, write_node,
};
pub use dtnext_rules_core::mission::{
    ActivityClaim, BattleMissionCtx, GroupDef, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
    MISSION_STATE_LOCKED, MissionDef, MissionOutcome, PeriodRewardDef, daily_mission_group,
    daily_reward_group, is_unlocked, load_group, load_mission, load_period_reward,
    weekly_reward_group,
};
pub use dtnext_rules_core::mission::{
    on_accelerate_order, on_boost_potential, on_change_squad_name, on_complete_break_reward,
    on_delivery_order, on_edit_business_card, on_gain_intimacy, on_manufacture_settle,
    on_receive_social_point, on_recover_char_base_ap, on_recruit_start, on_send_clue,
    on_set_building_assist, on_shop_purchase, on_squad_formation, on_start_info_share,
    on_upgrade_skill, on_upgrade_specialization, on_visit_building, on_workshop_ex_bonus,
    on_workshop_synthesis,
};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::merge_items;
use dtnext_rules_core::str_list;
use std::collections::HashSet;
use std::sync::Arc;

use crate::activities::missions::stage_clear::StageMissionActivity;
use crate::activities::missions::{
    act3d0_daily, act9d0, act19side, act20side, act21side, act24side, act25side, act27side,
    act29side, act42side, act44side, act45side, act53side, activity_reward_window_open,
    default_activity, mainss, refresh_act24side_missions, stage_clear, update_act13d5_mission,
    update_act13d5_missions,
};
pub use crate::activities::missions::{
    record_act9d0_battle, refresh_act5d0, refresh_act9d0_missions, refresh_act32side_missions,
    refresh_act45side_missions, refresh_act55side_missions, refresh_default_activity_missions,
    refresh_informant, refresh_lone_trail, refresh_mainss_missions, refresh_siracusano,
    refresh_wolumonde,
};

mod activity_claims;
mod battle;
mod claims;

pub use activity_claims::confirm_activity_missions;
use activity_claims::{confirm_data_only_mission, requested_missions};
pub(crate) use battle::{
    CollectionBattle, on_act3d0_battle, on_act3d0_enemy_kills, on_collection_battle,
};
pub use battle::{on_battle_finish, on_battle_finish_with_enemy_stats};
use claims::grant_mission_rewards;
pub use claims::{
    auto_confirm_missions, confirm_mission, confirm_mission_group, confirm_mission_list,
    confirm_multi_group_missions, exchange_mission_rewards,
};

mod boss_rush;
pub mod collection;
mod guide_v3;
pub(crate) use guide_v3::project_initial_guide;

mod rewards;

pub(crate) use boss_rush::{
    BossRushBattleMissionCtx, record_boss_rush_battle, refresh_boss_rush_missions,
};

const RULES: MissionRules = MissionRules {
    external_progress: |pkg, meta| mainss::permanent_activity(pkg, meta).is_some(),
    grant: grant_mission_rewards,
};

pub fn refresh_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    let owned = owned_special_operators(state, pkg);
    refresh_with_operators(state, pkg, now, &owned, &mut None)
}

pub(crate) fn refresh_with_operators(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    owned: &HashSet<String>,
    checked: &mut Option<Arc<CheckedMissions>>,
) -> RuleResult<usize> {
    let mut touched = common::refresh_progress(state, pkg, now, owned, checked, &RULES)?;
    touched += guide_v3::refresh(state, pkg, now)?;
    Ok(touched)
}

pub(crate) fn on_newcomer_voucher_exchange(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    store: &str,
) -> RuleResult {
    if guide_v3::VOUCHER_STORES.contains(&store) {
        guide_v3::refresh(state, pkg, now)?;
    }
    Ok(())
}

pub(crate) fn on_newcomer_unlock(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    now: i64,
) -> RuleResult {
    if stage_id == crate::open_server::v3::UNLOCK_STAGE {
        crate::open_server::v3::refresh_daily(state, pkg, now)?;
        guide_v3::refresh(state, pkg, now)?;
    }
    Ok(())
}

/// Used for composed receipts only; item aggregation never merges character projections.
fn append_granted(out: &mut MissionOutcome, items: Vec<GrantedItem>, details: Vec<Value>) {
    merge_items(&mut out.items, items);
    out.reward_items.extend(details);
}

fn mark_claimed(state: &mut PlayerState, bucket: &str, id: &str) -> RuleResult {
    crate::reward_claim::mark(
        state,
        &["mission", "missions", bucket, id, "state"],
        MISSION_STATE_CLAIMED,
        common::MISSION_CLAIM_RULE,
    )
}

/// Cross-application share missions retain their own original schedule and reward source.
pub mod cross_app_share {
    use crate::grant::grant_rewards_with_chars;
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::reward::RewardDecodeError;

    pub struct ConfirmShareMission {
        pub share_mission_id: String,
    }

    pub struct ShareRewards {
        pub items: Vec<Value>,
    }

    pub fn confirm_share_mission(
        player: crate::PlayerEdit<'_>,
        package: &Package,
        now: i64,
        command: ConfirmShareMission,
    ) -> RuleResult<ShareRewards> {
        let state = player.state;
        let mission_id = command.share_mission_id.as_str();
        RuleError::reject_if(mission_id.is_empty(), "分享任务 ID 不能为空")?;
        let row = package
            .record("mission_table", "CrossAppShareMissions", mission_id)
            .or_bad_request("未知分享任务")?;
        RuleError::internal_if(
            row.str("ShareMissionId") != Some(mission_id),
            "分享任务配置主键不一致",
        )?;
        let start = row.require_i64("StartTime")?;
        let end = row.require_i64("EndTime")?;
        RuleError::reject_if(
            now < start || (end >= 0 && now > end),
            "分享任务不在开放时间内",
        )?;
        // 现有内容包没有条件模板。未知条件不能被当作无条件发奖。
        if row.str("CondTemplate").is_some_and(|name| !name.is_empty())
            || row.list("CondParam").is_some_and(|list| list.len() != 0)
        {
            return Err(RuleError::internal("分享任务包含未支持的条件"));
        }
        let limit = row.require_i64("LimitCount")?;
        RuleError::internal_if(limit < 0, "分享任务次数上限无效")?;

        let count_path = ["share", "shareMissions", mission_id, "counter"];
        let count = match state.get(&count_path) {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|count| (0..=i64::from(i32::MAX)).contains(count))
                .or_internal("分享任务次数无效")?,
        };
        if (limit > 0 && count >= limit) || count == i64::from(i32::MAX) {
            return Ok(ShareRewards { items: Vec::new() });
        }
        let rewards = reward_bundles(package, row)?;
        state.try_update(|next| {
            let items = grant_rewards_with_chars(next, package, now, &rewards)?.reward_items;
            crate::reward_claim::mark(next, &count_path, count + 1, "按分享次数上限领取分享任务奖励")?;
            Ok(ShareRewards { items })
        })
    }

    fn reward_bundles(package: &Package, mission: Record<'_>) -> RuleResult<Vec<RewardBundle>> {
        let list = some_or!(mission.list("RewardsList"), return Ok(Vec::new()));
        RewardBundle::try_from_list(package, list).map_err(|error| {
            RuleError::internal(match error {
                RewardDecodeError::InvalidRecord => "分享任务奖励格式无效",
                RewardDecodeError::MissingId => "分享任务奖励缺少物品 ID",
                RewardDecodeError::InvalidCount => "分享任务奖励数量无效",
                RewardDecodeError::InvalidType => "分享任务奖励物品类型无效",
            })
        })
    }
}
