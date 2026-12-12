use super::battle_support::resolve_tower_assists;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::player_commands! {
    create_game(req: request::ClimbTowerCreateGameRequest) => player_ops::tower::TowerCreateGame {
        tower: req.tower,
        is_hard: req.is_hard.unwrap_or(false),
    };
    init_god_card(req: request::ClimbTowerInitGodCardRequest) =>
        player_ops::tower::TowerInitGodCard { god_card_id: req.god_card_id };
    init_game(req: request::ClimbTowerInitGameRequest) =>
        player_ops::tower::TowerInitGame { strategy: req.strategy, tactical: req.tactical };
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

crate::bindings::player_commands! {
    battle_start(req: request::ClimbTowerBattleStartRequest) =>
        player_ops::tower::TowerBattleStart { stage_id: req.stage_id };
    battle_finish(req: request::ClimbTowerBattleFinishRequest) =>
        player_ops::tower::TowerBattleFinish { data: req.data };
    halftime_recruit(req: request::ClimbTowerHalftimeRecruitRequest) =>
        player_ops::tower::TowerRecruit {
            group_id: req.group_id.unwrap_or_default(),
            char_id: req.char_id.unwrap_or_default(),
            give_up: req.give_up.unwrap_or(false),
        };
    recrute_sub_god_card(req: request::ClimbTowerRecruitSubGodCardRequest) =>
        player_ops::tower::TowerChooseSubGodCard { sub_god_card_id: req.sub_god_card_id };
    settle_game(_: ()) => player_ops::tower::TowerSettleGame {};
    layer_reward(req: request::ClimbTowerLayerFirstPassRewardRequest) =>
        player_ops::tower::TowerLayerReward { tower: req.tower, layers: req.layers };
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
