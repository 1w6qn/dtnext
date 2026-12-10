use dtnext_shard::player_ops;
use dtnext_contract::{request, response};
use dtnext_rules::TemplateShopPurchase;
use dtnext_shard::PlayerUpdate;

use super::PlayerResponse;
use crate::server::PostContext;

pub(crate) async fn buy_good(
    ctx: PostContext<'_>,
    request: request::TemplateBuyGoodRequest,
) -> PlayerResponse {
    let command = TemplateShopPurchase {
        shop_id: request.shop_id,
        good_id: request.good_id,
        count: request.count,
    };
    let update = PlayerUpdate::template_shop(|outcome, delta| {
        Ok(response::template_shop_buy_good_body(&serde_json::to_vec(&outcome.items)?, delta))
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn get_good_list(ctx: PostContext<'_>, req: request::TemplateGetGoodListRequest) -> PlayerResponse {
    ctx.player().execute(player_ops::shop::TemplateShopGetGoodList { shop_id: req.shop_id }).await
}
