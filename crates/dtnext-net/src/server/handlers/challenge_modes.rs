use super::battle_support::resolve_assist_snapshot;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use dtnext_shard::player_ops;

pub(crate) async fn vec_break_v2_get_season_record(
    ctx: PostContext<'_>,
    _: request::VecBreakV2SeasonRecordRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::vec_break::VecBreakSeasonRecord {}).await
}

pub(crate) async fn rune_battle_start(
    ctx: PostContext<'_>,
    request: request::RuneStartBattleRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::rune::RuneArchiveBattleStart { request }).await
}

pub(crate) async fn rune_battle_finish(
    ctx: PostContext<'_>,
    request: request::RuneFinishBattleRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::rune::RuneArchiveBattleFinish { data: request.data }).await
}

pub(crate) async fn vec_break_original_set_defend(
    ctx: PostContext<'_>,
    req: request::VecBreakSetDefendRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakSetDefend {
            version: VecBreakVersion::Original,
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad_slots: req.squad_slots,
        })
        .await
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

pub(crate) async fn vec_break_original_battle_finish(
    ctx: PostContext<'_>,
    req: request::VecBreakFinishBattleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakOriginalFinish {
            data: req.data,
            battle_data: req.battle_data,
        })
        .await
}

pub(crate) async fn vec_break_v2_change_buff_list(
    ctx: PostContext<'_>,
    req: request::VecBreakV2ChangeBuffRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakChangeBuff {
            activity_id: req.activity_id,
            buff_list: req.buff_list,
        })
        .await
}

pub(crate) async fn vec_break_v2_set_defend(
    ctx: PostContext<'_>,
    req: request::VecBreakV2SetDefendRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakSetDefend {
            version: VecBreakVersion::V2,
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad_slots: req.squad_slots,
        })
        .await
}

pub(crate) async fn vec_break_v2_defend_start(
    ctx: PostContext<'_>,
    req: request::VecBreakV2DefendStartBattleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakDefendStart {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad: req.squad,
        })
        .await
}

pub(crate) async fn vec_break_v2_defend_finish(
    ctx: PostContext<'_>,
    req: request::VecBreakV2DefendFinishBattleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakDefendFinish {
            data: req.data,
            battle_data: req.battle_data,
        })
        .await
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

pub(crate) async fn vec_break_v2_battle_finish(
    ctx: PostContext<'_>,
    req: request::VecBreakV2OffenseFinishBattleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::vec_break::VecBreakOffenseFinish {
            data: req.data,
            battle_data: req.battle_data,
        })
        .await
}

pub(crate) async fn recal_rune_battle_start(
    ctx: PostContext<'_>,
    req: request::RecalRuneBattleStartRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::rune::RecalRuneBattleStart {
            season_id: req.season_id,
            stage_id: req.stage_id,
            runes: req.runes,
        })
        .await
}

pub(crate) async fn recal_rune_battle_finish(
    ctx: PostContext<'_>,
    req: request::RecalRuneBattleFinishRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::rune::RecalRuneBattleFinish { data: req.data }).await
}

pub(crate) async fn recal_rune_gain_season_reward(
    ctx: PostContext<'_>,
    req: request::RecalRuneSeasonRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::rune::RecalRuneSeasonReward {
            season_id: req.season_id,
            reward_type: req.reward_type,
        })
        .await
}
