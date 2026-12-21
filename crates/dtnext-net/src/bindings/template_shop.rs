use dtnext_shard::player_ops;
use dtnext_contract::{request, response};
use dtnext_rules::TemplateShopPurchase;
use dtnext_shard::PlayerUpdate;

use super::PlayerResponse;
use crate::server::PostContext;

crate::bindings::player_commands! {
    buy_good(request: request::TemplateBuyGoodRequest) => PlayerUpdate::template_shop(|outcome, delta| {
        Ok(response::template_shop_buy_good_body(&serde_json::to_vec(&outcome.items)?, delta))
    }).bind(TemplateShopPurchase {
        shop_id: request.shop_id,
        good_id: request.good_id,
        count: request.count,
    });
    get_good_list(req: request::TemplateGetGoodListRequest) =>
        player_ops::shop::TemplateShopGetGoodList { shop_id: req.shop_id };
}
