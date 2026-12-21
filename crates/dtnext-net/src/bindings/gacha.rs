use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;

crate::bindings::player_commands! {
    advanced_gacha(req: request::AdvancedGachaRequest) =>
        player_ops::gacha::GachaAdvanced {
            pool_id: req.pool_id,
            use_tkt: req.use_tkt,
            item_id: req.item_id,
        };
    ten_advanced_gacha(req: request::TenAdvancedGachaRequest) =>
        player_ops::gacha::GachaTenAdvanced {
            pool_id: req.pool_id,
            use_tkt: req.use_tkt,
            item_list: req.item_list,
        };
    get_pool_detail(req: request::GetDetailGachaRequest) =>
        player_ops::gacha::GachaPoolDetail {
            pool_id: req.pool_id,
            group_type: req.gacha_obj_group_type,
        };
    choose_pool_up(req: request::ChoosePoolUpRequest) =>
        player_ops::gacha::GachaChoosePoolUp {
            pool_id: req.pool_id,
            choose_char: req.choose_char,
        };
    get_free_char(req: request::GetFreeCharRequest) =>
        player_ops::gacha::GachaFreeChar { pool_id: req.pool_id };
}
