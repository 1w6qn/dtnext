use super::battle_support::resolve_assist_snapshot;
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
    rune_battle_finish(request: request::RuneFinishBattleRequest) =>
        player_ops::rune::RuneArchiveBattleFinish { data: request.data };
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
    let assist_char = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist_friend,
    )
    .await
    {
        Ok(assist_char) => assist_char,
        Err(response) => return response,
    };
    ctx.player()
        .execute(player_ops::vec_break::VecBreakOriginalStart {
            stage_id: req.stage_id,
            squad: req.squad,
            assist_char,
        })
        .await
}

crate::bindings::player_commands! {
    vec_break_original_battle_finish(req: request::VecBreakFinishBattleRequest) =>
        player_ops::vec_break::VecBreakOriginalFinish {
            data: req.data,
            battle_data: req.battle_data,
        };
    vec_break_v2_change_buff_list(req: request::VecBreakV2ChangeBuffRequest) =>
        player_ops::vec_break::VecBreakChangeBuff {
            activity_id: req.activity_id,
            buff_list: req.buff_list,
        };
    vec_break_v2_set_defend(req: request::VecBreakV2SetDefendRequest) =>
        player_ops::vec_break::VecBreakSetDefend {
            version: VecBreakVersion::V2,
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad_slots: req.squad_slots,
        };
    vec_break_v2_defend_start(req: request::VecBreakV2DefendStartBattleRequest) =>
        player_ops::vec_break::VecBreakDefendStart {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad: req.squad,
        };
    vec_break_v2_defend_finish(req: request::VecBreakV2DefendFinishBattleRequest) =>
        player_ops::vec_break::VecBreakDefendFinish {
            data: req.data,
            battle_data: req.battle_data,
        };
}

pub(crate) async fn vec_break_v2_battle_start(
    ctx: PostContext<'_>,
    req: request::VecBreakV2OffenseStartBattleRequest,
) -> PlayerResponse {
    let assist_char = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist_friend,
    )
    .await
    {
        Ok(assist_char) => assist_char,
        Err(response) => return response,
    };
    ctx.player()
        .execute(player_ops::vec_break::VecBreakOffenseStart {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad: req.squad,
            assist_char,
        })
        .await
}

crate::bindings::player_commands! {
    vec_break_v2_battle_finish(req: request::VecBreakV2OffenseFinishBattleRequest) =>
        player_ops::vec_break::VecBreakOffenseFinish {
            data: req.data,
            battle_data: req.battle_data,
        };
    recal_rune_battle_start(req: request::RecalRuneBattleStartRequest) =>
        player_ops::rune::RecalRuneBattleStart {
            season_id: req.season_id,
            stage_id: req.stage_id,
            runes: req.runes,
        };
    recal_rune_battle_finish(req: request::RecalRuneBattleFinishRequest) =>
        player_ops::rune::RecalRuneBattleFinish { data: req.data };
    recal_rune_gain_season_reward(req: request::RecalRuneSeasonRewardRequest) =>
        player_ops::rune::RecalRuneSeasonReward {
            season_id: req.season_id,
            reward_type: req.reward_type,
        };
}
