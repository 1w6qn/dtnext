use super::battle_support::resolve_tower_assists;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    tower => [player_ops::tower] {
        create_game(req) => player_ops::tower::CreateGame {
            tower: req.tower,
            is_hard: req.is_hard.unwrap_or(false),
        };
        halftime_recruit(req) =>
            player_ops::tower::HalftimeRecruit {
                group_id: req.group_id.unwrap_or_default(),
                char_id: req.char_id.unwrap_or_default(),
                give_up: req.give_up.unwrap_or(false),
            };
        settle_game(_) => player_ops::tower::SettleGame {};
        season_missons_award(req) prepare {
            let Ok(mission_ids) = serde_json::from_value::<Option<Vec<String>>>(req.mission_ids) else {
                return bad_request();
            };
        } => player_ops::tower::SeasonMissionAward {
            mission_ids: mission_ids.unwrap_or_default(),
        };
        sweep_game(req) prepare {
            let Ok(inst_ids) = serde_json::from_value::<Option<Vec<i64>>>(req.inst_ids) else {
                return bad_request();
            };
        } => player_ops::tower::SweepGame {
            tower: req.tower,
            is_hard: req.is_hard,
            item_id: req.item_id,
            inst_ids: inst_ids.unwrap_or_default(),
        };
    };
    manual { init_card, }
    [player_ops::tower] { recrute_sub_god_card as ChooseSubGodCard, }
}

pub(crate) async fn init_card(
    ctx: PostContext<'_>,
    req: request::ClimbTowerInitSquadRequest,
) -> PlayerResponse {
    let resolved_assists = match resolve_tower_assists(
        ctx.state,
        &ctx.uid,
        ctx.now,
        &req.assist,
    )
    .await
    {
        Ok(assists) => assists,
        Err(response) => return response,
    };
    ctx.player()
        .execute(player_ops::tower::InitCard {
            slots: req.slots,
            assist: req.assist,
            resolved_assists,
        })
        .await
}
