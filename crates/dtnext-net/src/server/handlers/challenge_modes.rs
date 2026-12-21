use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use dtnext_shard::player_ops;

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
}

pub(crate) async fn vec_break_original_battle_start(
    ctx: PostContext<'_>,
    req: request::VecBreakStartBattleRequest,
) -> PlayerResponse {
    ctx.execute_with_assist(&req.assist_friend, |assist_char| player_ops::vec_break::VecBreakOriginalStart {
        stage_id: req.stage_id,
        squad: req.squad,
        assist_char,
    })
    .await
}

crate::bindings::player_commands! {
    vec_break_original_battle_finish(request::VecBreakFinishBattleRequest =>
        player_ops::vec_break::VecBreakOriginalFinish { data, battle_data });
    vec_break_v2_change_buff_list(request::VecBreakV2ChangeBuffRequest =>
        player_ops::vec_break::VecBreakChangeBuff { activity_id, buff_list });
    vec_break_v2_set_defend(req: request::VecBreakV2SetDefendRequest) =>
        player_ops::vec_break::VecBreakSetDefend {
            version: VecBreakVersion::V2,
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad_slots: req.squad_slots,
        };
    vec_break_v2_defend_start(request::VecBreakV2DefendStartBattleRequest =>
        player_ops::vec_break::VecBreakDefendStart { activity_id, stage_id, squad });
    vec_break_v2_defend_finish(request::VecBreakV2DefendFinishBattleRequest =>
        player_ops::vec_break::VecBreakDefendFinish { data, battle_data });
}

pub(crate) async fn vec_break_v2_battle_start(
    ctx: PostContext<'_>,
    req: request::VecBreakV2OffenseStartBattleRequest,
) -> PlayerResponse {
    ctx.execute_with_assist(&req.assist_friend, |assist_char| player_ops::vec_break::VecBreakOffenseStart {
        activity_id: req.activity_id,
        stage_id: req.stage_id,
        squad: req.squad,
        assist_char,
    })
    .await
}

crate::bindings::player_commands! {
    vec_break_v2_battle_finish(request::VecBreakV2OffenseFinishBattleRequest =>
        player_ops::vec_break::VecBreakOffenseFinish { data, battle_data });
    recal_rune_battle_start(request::RecalRuneBattleStartRequest =>
        player_ops::rune::RecalRuneBattleStart { season_id, stage_id, runes });
    recal_rune_battle_finish(request::RecalRuneBattleFinishRequest =>
        player_ops::rune::RecalRuneBattleFinish { data });
    recal_rune_gain_season_reward(request::RecalRuneSeasonRewardRequest =>
        player_ops::rune::RecalRuneSeasonReward { season_id, reward_type });
}
