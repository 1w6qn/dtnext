use super::battle_support::resolve_tower_assists;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    tower => [player_ops::tower];
    manual { init_card, }
    [player_ops::tower] {
        recrute_sub_god_card as ChooseSubGodCard,
        season_missons_award as SeasonMissionAward,
    }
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
