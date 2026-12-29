use crate::server::*;
use crate::server::bindings::PlayerResponse;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use dtnext_shard::player_ops;
use dtnext_shard::player_ops::vec_break::VecBreakSetDefend;

crate::server::bindings::forward_commands! {
    challenge_modes {
        rune_battle_start(request) =>
            player_ops::rune::RuneArchiveBattleStart { request };
    };
    [VecBreakSetDefend { version = VecBreakVersion }] {
        vec_break_original_set_defend as Original,
        vec_break_v2_set_defend as V2,
    }
    [player_ops::vec_break] {
        vec_break_original_battle_start as VecBreakOriginalStart via execute_with_assist(assist_char),
        vec_break_v2_battle_start as VecBreakOffenseStart via execute_with_assist(assist_char),
        vec_break_v2_get_season_record as VecBreakSeasonRecord,
        vec_break_original_battle_finish as VecBreakOriginalFinish,
        vec_break_v2_change_buff_list as VecBreakChangeBuff,
        vec_break_v2_defend_start as VecBreakDefendStart,
        vec_break_v2_defend_finish as VecBreakDefendFinish,
        vec_break_v2_battle_finish as VecBreakOffenseFinish,
    }
    [player_ops::rune] {
        rune_battle_finish as RuneArchiveBattleFinish,
        recal_rune_battle_start, recal_rune_battle_finish,
        recal_rune_gain_season_reward as RecalRuneSeasonReward,
    }
}
