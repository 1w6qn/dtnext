use dtnext_contract::{request, response};
use dtnext_rules::TemplateShopPurchase;
use dtnext_shard::PlayerUpdate;

use super::{PlayerContext, PlayerResponse};

pub(crate) async fn buy_good(
    player: PlayerContext<'_>,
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
    player.update(update, command).await
}
