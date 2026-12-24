use super::battle_support::resolve_tower_assists;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    tower;
    [player_ops::tower] {
        init_god_card as TowerInitGodCard, init_game as TowerInitGame,
        battle_start as TowerBattleStart, battle_finish as TowerBattleFinish,
        recrute_sub_god_card as TowerChooseSubGodCard, layer_reward as TowerLayerReward,
    }
}

crate::bindings::player_commands! {
    create_game(req: request::ClimbTowerCreateGameRequest) => player_ops::tower::TowerCreateGame {
        tower: req.tower,
        is_hard: req.is_hard.unwrap_or(false),
    };
}

pub(crate) async fn init_card(
    ctx: PostContext<'_>,
    req: request::ClimbTowerInitSquadRequest,
) -> PlayerResponse {
    let resolved_assists = match resolve_tower_assists(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist,
    )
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
    halftime_recruit(req: request::ClimbTowerHalftimeRecruitRequest) =>
        player_ops::tower::TowerRecruit {
            group_id: req.group_id.unwrap_or_default(),
            char_id: req.char_id.unwrap_or_default(),
            give_up: req.give_up.unwrap_or(false),
        };
    settle_game(_: ()) => player_ops::tower::TowerSettleGame {};
    season_missons_award(req: request::ClimbTowerSeasonMissionAwardRequest) prepare {
        let Ok(mission_ids) = serde_json::from_value::<Option<Vec<String>>>(req.mission_ids) else {
            return bad_request();
        };
    } => player_ops::tower::TowerSeasonMissionAward {
        mission_ids: mission_ids.unwrap_or_default(),
    };
    sweep_game(req: request::ClimbTowerSweepRequest) prepare {
        let Ok(inst_ids) = serde_json::from_value::<Option<Vec<i64>>>(req.inst_ids) else {
            return bad_request();
        };
    } => player_ops::tower::TowerSweepGame {
        tower: req.tower,
        is_hard: req.is_hard,
        item_id: req.item_id,
        inst_ids: inst_ids.unwrap_or_default(),
    };
}
