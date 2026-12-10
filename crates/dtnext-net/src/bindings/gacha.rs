use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;

pub(crate) async fn advanced_gacha(
    ctx: PostContext<'_>,
    req: request::AdvancedGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::gacha::GachaAdvanced {
            pool_id: req.pool_id,
            use_tkt: req.use_tkt,
            item_id: req.item_id,
        })
        .await
}

pub(crate) async fn ten_advanced_gacha(
    ctx: PostContext<'_>,
    req: request::TenAdvancedGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::gacha::GachaTenAdvanced {
            pool_id: req.pool_id,
            use_tkt: req.use_tkt,
            item_list: req.item_list,
        })
        .await
}

pub(crate) async fn get_pool_detail(
    ctx: PostContext<'_>,
    req: request::GetDetailGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::gacha::GachaPoolDetail {
            pool_id: req.pool_id,
            group_type: req.gacha_obj_group_type,
        })
        .await
}

pub(crate) async fn choose_pool_up(
    ctx: PostContext<'_>,
    req: request::ChoosePoolUpRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::gacha::GachaChoosePoolUp {
            pool_id: req.pool_id,
            choose_char: req.choose_char,
        })
        .await
}

pub(crate) async fn get_free_char(
    ctx: PostContext<'_>,
    req: request::GetFreeCharRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::gacha::GachaFreeChar {
            pool_id: req.pool_id,
        })
        .await
}
