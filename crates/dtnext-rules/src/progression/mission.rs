//! 任务入口。按玩法选择进度来源、领取条件及奖励策略，共用进度计算和领取顺序。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER, PROFESSION_ENUM,
};
use dtnext_rules_core::mission::{
    activity_definitions, activity_group, activity_mission, activity_missions, advance_collection_branch,
    battle_stat_count, binary_progress, complete_rewardless_activity_group, conditions_met, group_unlocked,
    int_or, mission_node, param_at, progress_full, saved_value, set_node, stage_state, state_of, state_path,
    target_of, write_mission_node, write_node, ACTIVITY_CLASS, ACTIVITY_MISSION_TYPE, ACTIVITY_TABLE,
    SPECIAL_OPERATOR_MISSION_TYPE,
};
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_rules_core::str_list;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::mission_progress::{
    self as common, evaluate_value, power_ids_of, special_operator_mission, MissionRules,
};
pub use super::mission_progress::{
    on_char_upgrade, on_cost_ap, on_diy_comfort, on_evolve_char, on_gain_team_char, on_set_assist_char_list,
    refresh_mission_period, sync_sub_missions, MissionOutcome,
};
pub(crate) use super::mission_progress::{
    owned_special_operators, special_training_completed, CheckedMissions,
};
use crate::{GrantedItem, RuleError};
pub use dtnext_rules_core::mission::{
    add_progress, daily_mission_group, daily_reward_group, is_unlocked, load_group, load_mission,
    load_period_reward, mission_period_due, weekly_reward_group, BattleMissionCtx, GroupDef, MissionDef,
    PeriodRewardDef, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED,
};
pub use dtnext_rules_core::mission::{
    add_progress_branch, on_accelerate_order, on_boost_potential, on_change_squad_name,
    on_complete_break_reward, on_delivery_order, on_edit_business_card, on_gain_intimacy,
    on_manufacture_settle, on_receive_social_point, on_recover_char_base_ap, on_recruit_start, on_send_clue,
    on_set_building_assist, on_shop_purchase, on_squad_formation, on_start_info_share, on_upgrade_skill,
    on_upgrade_specialization, on_visit_building, on_workshop_ex_bonus, on_workshop_synthesis,
};

use crate::activities::missions::stage_clear::StageMissionActivity;
use crate::activities::missions::{
    act19side, act20side, act21side, act24side, act25side, act27side, act29side, act32side, act36side,
    act3d0_daily, act42side, act44side, act45side, act53side, act54side, act9d0, activity_reward_window_open,
    default_activity, mainss, refresh_act24side_missions, stage_clear, update_act13d5_mission,
    update_act13d5_missions,
};
pub use crate::activities::missions::{
    record_act9d0_battle, refresh_act32side_missions, refresh_act45side_missions, refresh_act55side_missions,
    refresh_act5d0, refresh_act9d0_missions, refresh_default_activity_missions, refresh_firework_missions,
    refresh_informant, refresh_lone_trail, refresh_mainss_missions, refresh_siracusano, refresh_wolumonde,
};

mod activity_claims;
mod battle;
mod claims;

use activity_claims::{
    activity_claim_ids, confirm_activity_group, confirm_activity_ids, confirm_data_only_mission, DuplicateIds,
};
pub use activity_claims::{confirm_activity_missions, ActivityClaim};
pub(crate) use battle::{on_act3d0_battle, on_act3d0_enemy_kills, on_collection_battle, CollectionBattle};
pub use battle::{on_battle_finish, on_battle_finish_with_enemy_stats, on_stage_cleared};
use claims::grant_mission_rewards;
pub use claims::{
    auto_confirm_missions, auto_confirm_missions_v2, confirm_mission, confirm_mission_group,
    confirm_mission_group_v2, confirm_mission_list, confirm_mission_list_atomic,
    confirm_multi_group_missions, confirm_multi_group_missions_atomic, confirm_single_mission,
    exchange_mission_rewards, exchange_mission_rewards_v2,
};

mod boss_rush;
pub mod collection;
mod guide_v3;
pub(crate) mod interlock;
pub mod main_buff;
pub mod mission_only;
#[path = "mission_rewards_v2.rs"]
mod mission_rewards_v2;
pub(crate) mod multiplay;
mod multiplay_v3;
mod multiplay_verify2;

pub(crate) use boss_rush::{record_boss_rush_battle, refresh_boss_rush_missions, BossRushBattleMissionCtx};
pub(crate) use multiplay_v3::{
    multiplay_v3_medal_progress, record_multiplay_v3_battle, refresh_multiplay_v3_missions,
};
pub(crate) use multiplay_verify2::{multiplay_verify2_medal_progress, refresh_multiplay_verify2_missions};

const RULES: MissionRules = MissionRules {
    external_progress: |pkg, meta| mainss::permanent_activity(pkg, meta).is_some(),
    grant: grant_mission_rewards,
};

/// 登录/同步时刷新：重置、修复、SUB 解锁、进行中任务回算。
pub fn refresh_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    let owned = owned_special_operators(state, pkg);
    refresh_with_operators(state, pkg, now, &owned, &mut None)
}

pub(crate) fn refresh_with_operators(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    owned: &HashSet<String>,
    checked: &mut Option<Arc<CheckedMissions>>,
) -> Result<usize, RuleError> {
    let mut touched = common::refresh_progress(state, pkg, now, owned, checked, &RULES)?;
    touched += guide_v3::refresh(state, pkg, now)?;
    Ok(touched)
}

pub(crate) fn on_newcomer_unlock(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if stage_id == crate::open_server::v3::UNLOCK_STAGE {
        crate::open_server::v3::refresh_daily(state, pkg, now)?;
        guide_v3::refresh(state, pkg, now)?;
    }
    Ok(())
}

fn mark_claimed(state: &mut PlayerState, bucket: &str, id: &str) -> Result<(), RuleError> {
    state.set_i64(
        &["mission", "missions", bucket, id, "state"],
        MISSION_STATE_CLAIMED,
    )?;
    Ok(())
}
