use dtnext_data::Package;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::mission::{
    activity_definitions, activity_group, activity_mission, activity_missions, battle_stat_count,
    binary_progress, complete_rewardless_activity_group, conditions_met, ensure_group_marker,
    group_mission_rows, group_unlocked, int_or, load_group, meta_from_record, meta_of, param_at,
    progress_entries, progress_full, saved_value, set_node, stage_complete_times, state_of,
    state_path, target_of, write_node, BattleMissionCtx, GroupDef, MissionDef, ACTIVITY_MISSION_TYPE,
    ACTIVITY_TABLE, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) mod act11d0;
mod act13d5;
pub(crate) mod act19side;
pub(crate) mod act20side;
pub(crate) mod act21side;
pub(crate) mod act24side;
pub(crate) mod act25side;
pub(crate) mod act27side;
pub(crate) mod act29side;
pub(crate) mod act3d0_daily;
pub(crate) mod act42side;
pub(crate) mod act44side;
pub(crate) mod act45side;
pub(crate) mod act53side;
mod act5d0;
pub(crate) mod act9d0;
mod deepsea;
pub(crate) mod default_activity;
pub(crate) mod halfidle;
pub(crate) mod mainss;
pub(crate) mod stage_clear;
pub(crate) mod stage_records;
pub use stage_records::{refresh_act32side_missions, refresh_act55side_missions};
pub(crate) use stage_records::{advance_act55side_missions, refresh_act36side_missions, refresh_act54side_missions};

pub use act11d0::refresh_wolumonde;
pub(crate) use act11d0::{record_wolumonde_battle, WolumondeBattle};
pub(crate) use act19side::{record_act19side_battle, refresh_act19side_missions};
pub(crate) use act20side::{
    record_act20side, record_act20side_battle, refresh_act20side, Act20sideBattle, Act20sideEvent,
};
pub use act21side::refresh_siracusano;
pub(crate) use act21side::{record_siracusano_battle, SiracusanoBattle};
pub(crate) use act24side::{record_act24side_battle, refresh_act24side_missions};
pub(crate) use act25side::record_lone_trail_battle;
pub use act25side::refresh_lone_trail;
pub(crate) use act27side::{record_act27side_battle, refresh_act27side_missions, Act27sideBattle};
pub(crate) use act29side::{
    act29side_reward_edition, record_act29side_battle, refresh_act29side_missions, refresh_tuning_missions,
    saved_tuning_completions,
};
pub(crate) use act42side::{record_gunsmith_battle, refresh_gunsmith_missions};
pub(crate) use act44side::record_informant_battle;
pub use act44side::refresh_informant;
pub(crate) use act45side::record_act45side_battle;
pub use act45side::refresh_act45side_missions;
pub(crate) use act53side::refresh as refresh_arkodc_missions;
pub(crate) use act5d0::record_act5d0_battle;
pub use act5d0::refresh_act5d0;
pub use act9d0::{record_act9d0_battle, refresh_act9d0_missions};
pub(crate) use dtnext_rules_core::mission::activity_battle_event_count;
pub(crate) use deepsea::{
    deepsea_mission_ready, on_deepsea_battle_finish, on_deepsea_coin_gain,
    refresh_deepsea_missions, DeepSeaBattleMissionCtx,
};
pub(crate) use default_activity::record_battle as record_default_activity_battle;
pub use default_activity::refresh as refresh_default_activity_missions;
pub(crate) use halfidle::refresh as refresh_halfidle_missions;
pub(crate) use mainss::advance_mainss_missions;
pub use mainss::refresh_mainss_missions;
pub(crate) use mainss::refresh_mainss_permanent_missions;
pub(crate) use stage_clear::StageMissionActivity;

pub(crate) use act13d5::{refresh_act13d5_missions, update_act13d5_mission, update_act13d5_missions};
use deepsea::activity_stage_condition;

fn unlocked_missions(state: &mut PlayerState, pkg: &Package, edition: &str) -> Vec<MissionDef> {
    activity_missions(pkg, edition)
        .filter(|(group, _)| group_unlocked(state, group))
        .map(|(_, missions)| missions)
        .unwrap_or_default()
}

fn mission_active(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED && conditions_met(state, pkg, meta)
}

fn stage_completions(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    param_at(meta, 1)
        .split('^')
        .filter_map(|stage| stage_cleared(state, stage).then(|| stage_complete_times(state, stage).max(0)))
        .fold(0, i64::saturating_add)
}

fn stage_progress(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    dtnext_rules_core::mission::counter_or_stage_progress(state, meta).unwrap_or(-1)
}

pub(crate) fn activity_reward_window_open(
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
        return crate::default_activity::rewarding(pkg, now) && crate::default_activity::entered(state);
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
    dtnext_rules_core::activity::window::mission_reward_open(pkg, &meta.mission_group, now)
}
