use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    challenge_modes;
    [player_ops::vec_break] {
        vec_break_original_battle_finish as VecBreakOriginalFinish,
        vec_break_v2_change_buff_list as VecBreakChangeBuff,
        vec_break_v2_defend_start as VecBreakDefendStart,
        vec_break_v2_defend_finish as VecBreakDefendFinish,
        vec_break_v2_battle_finish as VecBreakOffenseFinish,
    }
    [player_ops::rune] {
        recal_rune_battle_start, recal_rune_battle_finish,
        recal_rune_gain_season_reward as RecalRuneSeasonReward,
    }
}

crate::bindings::player_commands! {
    vec_break_v2_get_season_record(_: request::VecBreakV2SeasonRecordRequest) =>
        player_ops::vec_break::VecBreakSeasonRecord {};
    rune_battle_start(request: request::RuneStartBattleRequest) =>
        player_ops::rune::RuneArchiveBattleStart { request };
    rune_battle_finish(request::RuneFinishBattleRequest => player_ops::rune::RuneArchiveBattleFinish { data });
    vec_break_original_set_defend(req: request::VecBreakSetDefendRequest) =>
        player_ops::vec_break::VecBreakSetDefend {
            version: VecBreakVersion::Original,
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad_slots: req.squad_slots,
        };
    vec_break_original_battle_start(req: request::VecBreakStartBattleRequest, execute_with_assist(assist_char)) =>
        player_ops::vec_break::VecBreakOriginalStart {
            stage_id: req.stage_id,
            squad: req.squad,
            assist_char,
        };
    vec_break_v2_set_defend(req: request::VecBreakV2SetDefendRequest) =>
        player_ops::vec_break::VecBreakSetDefend {
            version: VecBreakVersion::V2,
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad_slots: req.squad_slots,
        };
    vec_break_v2_battle_start(req: request::VecBreakV2OffenseStartBattleRequest, execute_with_assist(assist_char)) =>
        player_ops::vec_break::VecBreakOffenseStart {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad: req.squad,
            assist_char,
        };
}
