use super::battle_support::resolve_tower_assists;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

pub(crate) async fn create_game(
    ctx: PostContext<'_>,
    req: request::ClimbTowerCreateGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::tower::TowerCreateGame {
            tower: req.tower,
            is_hard: req.is_hard.unwrap_or(false),
        })
        .await
}

pub(crate) async fn init_god_card(
    ctx: PostContext<'_>,
    req: request::ClimbTowerInitGodCardRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::tower::TowerInitGodCard { god_card_id: req.god_card_id }).await
}

pub(crate) async fn init_game(
    ctx: PostContext<'_>,
    req: request::ClimbTowerInitGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::tower::TowerInitGame { strategy: req.strategy, tactical: req.tactical })
        .await
}

pub(crate) async fn init_card(
    ctx: PostContext<'_>,
    req: request::ClimbTowerInitSquadRequest,
) -> PlayerResponse {
    let resolved_assists =
        match resolve_tower_assists(&ctx.state, &ctx.uid, ctx.clock.server_time_seconds(), &req.assist)
            .await
        {
            Ok(assists) => assists,
            Err(response) => return response,
        };
    ctx.player()
        .execute(player_ops::tower::TowerInitCard {
            slots: req.slots,
            assist: req.assist,
            resolved_assists,
        })
        .await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::ClimbTowerBattleStartRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::tower::TowerBattleStart { stage_id: req.stage_id }).await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::ClimbTowerBattleFinishRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::tower::TowerBattleFinish { data: req.data }).await
}

pub(crate) async fn halftime_recruit(
    ctx: PostContext<'_>,
    req: request::ClimbTowerHalftimeRecruitRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::tower::TowerRecruit {
            group_id: req.group_id.unwrap_or_default(),
            char_id: req.char_id.unwrap_or_default(),
            give_up: req.give_up.unwrap_or(false),
        })
        .await
}

pub(crate) async fn recrute_sub_god_card(
    ctx: PostContext<'_>,
    req: request::ClimbTowerRecruitSubGodCardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::tower::TowerChooseSubGodCard { sub_god_card_id: req.sub_god_card_id })
        .await
}

pub(crate) async fn settle_game(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    ctx.player().execute(player_ops::tower::TowerSettleGame {}).await
}

pub(crate) async fn layer_reward(
    ctx: PostContext<'_>,
    req: request::ClimbTowerLayerFirstPassRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::tower::TowerLayerReward { tower: req.tower, layers: req.layers })
        .await
}

pub(crate) async fn season_missons_award(
    ctx: PostContext<'_>,
    req: request::ClimbTowerSeasonMissionAwardRequest,
) -> PlayerResponse {
    let mission_ids: Vec<String> = req
        .mission_ids
        .as_array()
        .map(|list| list.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    ctx.player().execute(player_ops::tower::TowerSeasonMissionAward { mission_ids }).await
}

pub(crate) async fn sweep_game(
    ctx: PostContext<'_>,
    req: request::ClimbTowerSweepRequest,
) -> PlayerResponse {
    let inst_ids = req
        .inst_ids
        .as_array()
        .map(|ids| ids.iter().filter_map(serde_json::Value::as_i64).collect())
        .unwrap_or_default();
    ctx.player()
        .execute(player_ops::tower::TowerSweepGame {
            tower: req.tower,
            is_hard: req.is_hard,
            item_id: req.item_id,
            inst_ids,
        })
        .await
}
