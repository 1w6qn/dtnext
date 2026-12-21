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

pub(crate) async fn ten_advanced_gacha(
    ctx: PostContext<'_>,
    req: request::TenAdvancedGachaRequest,
) -> PlayerResponse {
    let Some(item_list) = ticket_items(req.item_list) else {
        return crate::server::bad_request();
    };
    ctx.player().execute(player_ops::gacha::GachaTenAdvanced {
        pool_id: req.pool_id,
        use_tkt: req.use_tkt,
        item_list,
    }).await
}

fn ticket_items(value: serde_json::Value) -> Option<Vec<(String, i64)>> {
    use serde_json::Value;
    match value {
        Value::Null => Some(Vec::new()),
        Value::String(id) => Some(vec![(id, 1)]),
        Value::Object(map) => map.into_iter()
            .map(|(id, count)| Some((id, count.as_i64()?)))
            .collect(),
        Value::Array(rows) => rows.iter()
            .map(|row| Some((row["id"].as_str()?.to_owned(), row["count"].as_i64()?)))
            .collect(),
        _ => None,
    }
}
