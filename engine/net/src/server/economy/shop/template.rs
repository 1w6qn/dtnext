use dtnext_rules::TemplateShopPurchase;
use dtnext_shard::player_ops;

use super::{PlayerResponse, bind_purchases};
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    template_shop;
    [player_ops::shop] { get_good_list as TemplateShopGetGoodList, }
}

bind_purchases! {
    template_shop(TemplateShopPurchase);
    buy_good;
}
