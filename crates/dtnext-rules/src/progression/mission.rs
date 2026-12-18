//! 任务入口。按玩法选择进度来源、领取条件及奖励策略，共用进度计算和领取顺序。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER, PROFESSION_ENUM,
};
use dtnext_rules_core::mission::{
    activity_definitions, activity_group, activity_mission, activity_missions,
    advance_collection_branch, binary_progress, conditions_met, group_mission_rows,
    group_unlocked, int_or, meta_from_record, meta_of, mission_node, param_at, progress_entries,
    progress_full, saved_value, set_node, stage_complete_times, stage_state, state_of, state_path,
    target_of, write_mission_node, write_node, ACTIVITY_CLASS, ACTIVITY_MISSION_TYPE,
    ACTIVITY_TABLE, SPECIAL_OPERATOR_MISSION_TYPE,
};
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_rules_core::str_list;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::mission_progress::{
    self as common, battle_stat_count, ensure_group_marker, evaluate_value, power_ids_of,
    special_operator_mission, MissionRules,
};
pub(crate) use super::mission_progress::{
    advance_auto_activity_mission, complete_rewardless_activity_group,
    owned_special_operators, special_training_completed, CheckedMissions,
};
pub use super::mission_progress::{
    on_char_upgrade, on_cost_ap, on_diy_comfort, on_evolve_char, on_gain_team_char,
    on_set_assist_char_list, refresh_mission_period, sync_sub_missions, BattleMissionCtx,
    MissionOutcome,
};
pub use dtnext_rules_core::mission::{
    add_progress, is_unlocked, MISSION_STATE_LOCKED, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
    daily_mission_group, daily_reward_group, GroupDef, load_group, load_mission,
    load_period_reward, mission_period_due, MissionDef, PeriodRewardDef, weekly_reward_group,
};
pub use dtnext_rules_core::mission::{
    add_progress_branch, on_accelerate_order, on_boost_potential, on_change_squad_name,
    on_complete_break_reward, on_delivery_order,
    on_edit_business_card, on_gain_intimacy, on_manufacture_settle,
    on_receive_social_point, on_recover_char_base_ap, on_recruit_start, on_send_clue,
    on_set_building_assist, on_shop_purchase, on_squad_formation,
    on_start_info_share, on_upgrade_skill, on_upgrade_specialization, on_visit_building,
    on_workshop_ex_bonus, on_workshop_synthesis,
};
use crate::{GrantedItem, RuleError};

mod activity_claims;
mod battle;
mod claims;
mod deepsea;

use claims::grant_mission_rewards;
pub use claims::{
    auto_confirm_missions, auto_confirm_missions_v2, confirm_mission, confirm_mission_group,
    confirm_mission_group_v2, confirm_mission_list, confirm_mission_list_atomic,
    confirm_multi_group_missions, confirm_multi_group_missions_atomic, confirm_single_mission,
    exchange_mission_rewards, exchange_mission_rewards_v2,
};
pub use activity_claims::{ActivityClaim, confirm_activity_missions};
use activity_claims::{
    activity_claim_ids, confirm_activity_group, confirm_activity_ids, confirm_data_only_mission,
    confirm_loaded_activity_mission, DuplicateIds,
};
pub use battle::{
    on_battle_finish, on_battle_finish_with_enemy_stats,
    on_stage_cleared,
};
pub(crate) use battle::{
    CollectionBattle, on_act3d0_battle, on_act3d0_enemy_kills, on_collection_battle,
};
pub(crate) use deepsea::{
    activity_battle_event_count, deepsea_mission_ready, DeepSeaBattleMissionCtx,
    on_deepsea_battle_finish, on_deepsea_coin_gain, refresh_deepsea_missions,
};
use deepsea::activity_stage_condition;

#[path = "mission_rewards_v2.rs"]
mod mission_rewards_v2;
mod act3d0_daily;
mod act5d0;
mod guide_v3;
mod halfidle;
mod act11d0;
mod act9d0;
mod default_activity;
mod act19side;
mod act24side;
mod act27side;
mod act20side;
mod act21side;
mod act25side;
mod act29side;
mod act32side;
mod act36side;
mod act42side;
mod act44side;
mod act45side;
mod stage_clear;
mod act53side;
mod act54side;
mod act55side;
pub mod main_buff;
mod mainss;
pub mod mission_only;
pub mod collection;
mod boss_rush;
pub(crate) mod multiplay;
mod multiplay_v3;
mod multiplay_verify2;
pub(crate) mod interlock;

use stage_clear::StageMissionActivity;
pub use stage_clear::refresh_firework_missions;
pub(crate) use stage_clear::{record_act46side_battle, record_firework_battle, refresh_act46side_missions};

pub(crate) use act5d0::record_act5d0_battle;
pub use act5d0::refresh_act5d0;
pub(crate) use act11d0::{record_wolumonde_battle, WolumondeBattle};
pub use act9d0::{record_act9d0_battle, refresh_act9d0_missions};
pub use default_activity::refresh as refresh_default_activity_missions;
pub(crate) use default_activity::record_battle as record_default_activity_battle;
pub(crate) use act24side::{record_act24side_battle, refresh_act24side_missions};
pub(crate) use act27side::{record_act27side_battle, refresh_act27side_missions, Act27sideBattle};
pub use act11d0::refresh_wolumonde;
pub(crate) use act19side::{record_act19side_battle, refresh_act19side_missions};
pub(crate) use act20side::{
    record_act20side, record_act20side_battle, refresh_act20side, Act20sideBattle, Act20sideEvent,
};
pub(crate) use act21side::{record_siracusano_battle, SiracusanoBattle};
pub use act21side::refresh_siracusano;
pub(crate) use act25side::record_lone_trail_battle;
pub use act25side::refresh_lone_trail;
pub(crate) use act29side::{
    act29side_reward_edition, record_act29side_battle, refresh_act29side_missions,
    refresh_tuning_missions, saved_tuning_completions,
};
pub(crate) use act32side::record_act32side_battle;
pub use act32side::refresh_act32side_missions;
pub(crate) use act36side::{record_act36side_clear, refresh_act36side_missions};
pub(crate) use act42side::{record_gunsmith_battle, refresh_gunsmith_missions};
pub(crate) use act44side::record_informant_battle;
pub use act44side::refresh_informant;
pub(crate) use act45side::record_act45side_battle;
pub use act45side::refresh_act45side_missions;
pub(crate) use act53side::refresh as refresh_arkodc_missions;
pub(crate) use act54side::refresh_act54side_missions;
pub(crate) use act55side::advance_act55side_missions;
pub use act55side::refresh_act55side_missions;
pub(crate) use boss_rush::{refresh_boss_rush_missions, record_boss_rush_battle, BossRushBattleMissionCtx};
pub(crate) use halfidle::refresh as refresh_halfidle_missions;
pub(crate) use multiplay_v3::{
    multiplay_v3_medal_progress, record_multiplay_v3_battle, refresh_multiplay_v3_missions,
};
pub(crate) use multiplay_verify2::{
    multiplay_verify2_medal_progress, refresh_multiplay_verify2_missions,
};
pub(crate) use mainss::advance_mainss_missions;
pub(crate) use mainss::refresh_mainss_permanent_missions;
pub use mainss::refresh_mainss_missions;

const RULES: MissionRules = MissionRules {
    external_progress: |pkg, meta| mainss::permanent_activity(pkg, meta).is_some(),
    grant: grant_mission_rewards,
};

/// 登录/同步时刷新：重置、修复、SUB 解锁、进行中任务回算。
pub fn refresh_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let owned = owned_special_operators(state, pkg);
    refresh_with_operators(state, pkg, now, &owned, &mut None)
}

pub(crate) fn refresh_with_operators(
    state: &mut PlayerState, pkg: &Package, now: i64, owned: &HashSet<String>,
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
    state.set_i64(&["mission", "missions", bucket, id, "state"], MISSION_STATE_CLAIMED)?;
    Ok(())
}

pub(crate) fn act13side_mission_progress(state: &mut PlayerState, id: &str) -> (i64, i64) {
    let status = state_of(state, ACTIVITY_MISSION_TYPE, id);
    let value = progress_entries(state, ACTIVITY_MISSION_TYPE, id)
        .next()
        .map_or(0, |(_, value)| value);
    (status, value)
}

pub(crate) fn write_act13side_mission(
    state: &mut PlayerState,
    id: &str,
    status: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    write_mission_node(state, ACTIVITY_MISSION_TYPE, id, status, target, value.clamp(0, target))
}

pub(crate) fn refresh_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    update_act13d5_missions(state, pkg, now, None)
}

fn update_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    battle: Option<&BattleMissionCtx>,
) -> Result<usize, RuleError> {
    let Some(edition) = crate::act13d5::edition_at(pkg, now, battle.is_none()) else {
        return Ok(0);
    };
    if !crate::act13d5::unlocked(state) {
        return Ok(0);
    }
    let Some(group) = activity_group(pkg, edition) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for row in group_mission_rows(pkg, edition) {
        let Some(id) = row.str("Id") else {
            continue;
        };
        if group.mission_ids.iter().any(|mission_id| mission_id == id) {
            let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            touched += usize::from(update_act13d5_mission(state, pkg, &meta, battle)?);
        }
    }
    Ok(touched)
}

fn update_act13d5_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&BattleMissionCtx>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = saved_value(state, meta);
    let stages = param_at(meta, 1);
    let battle = battle.filter(|ctx| stages.split('^').any(|id| id == ctx.stage_id));
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(evaluate_value(state, pkg, meta)),
        // 复刻继承关卡存档，场外活动专区从本期战报累计。
        ("CompleteStageAct", "1") => {
            let required = int_or(param_at(meta, 3), 2);
            let cleared = battle.is_some_and(|ctx| ctx.complete_state >= required);
            saved.saturating_add(i64::from(cleared))
        }
        ("EnemyKill", "0") => saved.saturating_add(battle.map_or(0, |ctx| ctx.kills)),
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value.max(0))
}

fn activity_reward_window_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
) -> bool {
    if !group.mission_ids.iter().any(|id| id == &meta.id) || !group_unlocked(state, group) {
        return false;
    }
    if meta.mission_group == crate::default_activity::ID {
        return crate::default_activity::rewarding(pkg, now)
            && crate::default_activity::entered(state);
    }
    if crate::act13d5::is_edition(&meta.mission_group) {
        return crate::act13d5::unlocked(state)
            && crate::act13d5::edition_at(pkg, now, true) == Some(meta.mission_group.as_str());
    }
    if act19side::is_edition(&meta.mission_group) {
        return crate::act19side::entered(state)
            && crate::act19side::edition_at(pkg, now, true) == Some(meta.mission_group.as_str());
    }
    if crate::act9d0::is_activity(pkg, &meta.mission_group)
        && !crate::act9d0::custom_edition(&meta.mission_group)
    {
        return crate::act9d0::rewarding(pkg, &meta.mission_group, now)
            && crate::act9d0::entered(state, pkg, &meta.mission_group);
    }
    // 参考实现 activityId 精确匹配 MissionGroup.Id；不按 id 前缀猜测活动归属。
    let Some(activity) = pkg.record(ACTIVITY_TABLE, "BasicInfo", &meta.mission_group) else {
        return false;
    };
    let Some(start) = activity.i64("StartTime") else {
        return false;
    };
    let Some(reward_end) = activity.i64("RewardEndTime") else {
        return false;
    };
    // 活动玩法 EndTime 之后仍可能领奖；只以官方奖励截止时间裁决。
    start >= 0 && reward_end >= start && now >= start && now <= reward_end
}
