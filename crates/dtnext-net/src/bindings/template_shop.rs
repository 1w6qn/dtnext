use dtnext_contract::{request, response};
use dtnext_rules::TemplateShopPurchase;
use dtnext_shard::{PlayerUpdate, player_ops};

use super::PlayerResponse;
use crate::server::PostContext;

crate::bindings::forward_commands! {
    template_shop;
    [player_ops::shop] { get_good_list as TemplateShopGetGoodList, }
}

macro_rules! bind_purchase {
    (buy_good, $command:ident, $request:ident, $fields:tt, $encoder:ident,
     {item_list: Json, delta: Delta}, [new mapped ()]) => {
        crate::bindings::player_commands! {
            buy_good(req: request::$request) => PlayerUpdate::template_shop(|outcome, delta| {
                Ok(response::$encoder(&serde_json::to_vec(&outcome.items)?, delta))
            }).bind(crate::bindings::mapped_command!(req, TemplateShopPurchase, $fields));
        }
    };
    (get_good_list, $($args:tt)*) => {};
}

dtnext_contract::for_each_delta_handler!(template_shop, bind_purchase);
