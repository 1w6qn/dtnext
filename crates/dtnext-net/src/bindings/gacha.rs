use dtnext_shard::player_ops::gacha;

use super::PlayerResponse;
use crate::server::{bad_request, PostContext};

crate::bindings::forward_commands! {
    gacha => [gacha] {
        get_pool_detail(req) => gacha::GachaPoolDetail {
            pool_id: req.pool_id,
            group_type: req.gacha_obj_group_type,
        };
        ten_advanced_gacha(req) prepare {
            let Some(item_list) = ticket_items(req.item_list) else {
                return bad_request();
            };
        } => gacha::GachaTenAdvanced {
            pool_id: req.pool_id,
            use_tkt: req.use_tkt,
            item_list,
        };
    };
    [gacha] {
        advanced_gacha as GachaAdvanced,
        choose_pool_up as GachaChoosePoolUp,
        get_free_char as GachaFreeChar,
    }
}

fn ticket_items(value: serde_json::Value) -> Option<Vec<(String, i64)>> {
    use serde_json::Value;
    match value {
        Value::Null => Some(Vec::new()),
        Value::String(id) => Some(vec![(id, 1)]),
        Value::Object(map) => map
            .into_iter()
            .map(|(id, count)| Some((id, count.as_i64()?)))
            .collect(),
        Value::Array(rows) => rows
            .iter()
            .map(|row| Some((row["id"].as_str()?.to_owned(), row["count"].as_i64()?)))
            .collect(),
        _ => None,
    }
}
