use dtnext_rules_core::stage::rank_passed;
use super::{FIRST_BATTLE, SECOND_BATTLE};

// 内容表声明角色出现条件和操作。推进值由下一角色的出现条件和任务追踪条件确定。
pub(super) fn interaction_effects(actor: &str) -> Option<&'static [(&'static str, i64)]> {
    Some(match actor {
        "q001_logic_open_p1" => &[("q001_bool_game_open", 1)],
        "q001_om_home_p1" => &[("q001_prog", 1)],
        "q001_ia_a_p1" => &[("q001_bool_ia_a", 1)],
        "q001_ia_b_p1" => &[("q001_bool_ia_b", 1)],
        "q001_ia_c_p1" => &[("q001_bool_ia_c", 1)],
        "q001_mdw_intro_p1" => &[("q001_bool_mdw_saw", 1)],
        "q001_logic_mdw_saw_p1" => &[("q001_bool_ang_saw_mdw", 1)],
        "q001_om_home_p3" => &[("q001_prog", 2)],
        "q001_trig_bef_bat_p1" => &[("q001_prog", 3)],
        "q001_mdw_a_bef_bat_p2" => &[("q001_prog", 4)],
        "q001_logic_after_bat_p1" => &[("q001_bool_after_bat_dialog_done", 1)],
        "banner_controller_p1" => &[("q001_banner_showed", 1), ("q001_end", 1)],
        "zone_unlocker_p1" => &[("bool_zone2_unlocked", 1)],
        "q002_of_door_a_p1" => &[("q002_prog", 1)],
        "door_a_p3" => &[("q002_prog", 2)],
        "q002_trig_after_open_door_a_p1" => &[("q002_prog", 3)],
        "q002_worker_a_bef_fight_p1" => &[("q002_bool_worker_a_talked", 1)],
        "q002_worker_b_bef_fight_p1" => &[("q002_bool_worker_b_talked", 1)],
        "q002_worker_c_bef_fight_p1" => &[("q002_bool_worker_c_intro", 1)],
        "obst_a_p2" => &[("obst_a_removed", 1)],
        "obst_b_p2" => &[("obst_b_removed", 1)],
        "q002_worker_c_bef_fight_p3" => &[("q002_bool_worker_c_talked", 1)],
        "q002_trig_all_worker_talked_p1" => &[("q002_prog", 4)],
        "q002_om_fight_p1" => &[("q002_prog", 5)],
        "q002_logic_fighting_p1" => &[("q002_ang_fighting_dialog_done", 1)],
        "q002_pros_fighting_p1" => &[("q002_fighting_pros_talked", 1)],
        "q002_om_fight_p3" => &[("q002_prog", 6)],
        "q002_of_water_p1" => &[("q002_prog", 7)],
        "banner_controller_p2" => &[("q002_banner_showed", 1), ("q002_end", 1)],
        "zone_unlocker_p2" => &[("bool_zone3_unlocked", 1)],
        "global_unlocker_p1" => &[("bool_all_unlocked", 1)],
        "q003_logic_open_p1" => &[("q003_bool_game_open", 1)],
        "q003_trademan_open_p1" => &[("q003_prog", 1)],
        "q003_gpm_a_open_p1" => &[("q003_gpm_a_talk_done", 1)],
        "q003_gpm_b_open_p1" => &[("q003_gpm_b_talk_done", 1)],
        "q003_trademan_bat_p1" => &[("q003_prog", 2)],
        "q003_logic_after_bat_p1" => &[("q003_bool_after_bat_dialog_done", 1)],
        "q003_ia_right_water_p1" => &[("q003_bool_ia_right_water", 1)],
        "q003_ia_up_water_p1" => &[("q003_bool_ia_up_water", 1)],
        "q003_om_water_p1" => &[("q003_prog", 4)],
        "banner_controller_p3" => &[("q003_banner_showed", 1)],
        "tre_a_p1" => &[("tre_a_got", 1)],
        "tre_b_p1" => &[("tre_b_got", 1)],
        "tre_c_p1" => &[("tre_c_got", 1)],
        "tre_d_p1" => &[("tre_d_got", 1)],
        "tre_e_p1" => &[("tre_e_got", 1)],
        "q001_tre_mdw_bat_p1" => &[("q001_bool_tre_mdw_bat_got", 1)],
        "q003_tre_bpm_bat_p1" => &[("q003_bool_tre_bpm_bat_got", 1)],
        _ => return None,
    })
}

pub(super) fn reward_stage(actor: &str) -> Option<&'static str> {
    match actor {
        "q001_tre_mdw_bat_p1" => Some(FIRST_BATTLE),
        "q003_tre_bpm_bat_p1" => Some(SECOND_BATTLE),
        _ => None,
    }
}

pub(super) fn replay_condition(stage: &str) -> Option<(&'static str, i64)> {
    match stage {
        FIRST_BATTLE => Some(("q001_prog", 4)),
        SECOND_BATTLE => Some(("q003_prog", 3)),
        _ => None,
    }
}

pub(super) fn battle_effect(actor: &str, rank: i64) -> Option<(&'static str, i64, i64)> {
    match actor {
        "q001_mdw_a_bat_p1" => Some(("q001_prog", 4, 5)),
        "q003_bpm_bat_p2" if rank_passed(rank) => Some(("q003_prog", 2, 3)),
        _ => None,
    }
}
