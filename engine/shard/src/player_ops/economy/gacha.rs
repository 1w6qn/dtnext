use crate::persist::{OP_GACHA_CHOOSE_POOL_UP, OP_GACHA_FREE_CHAR};
use crate::*;
use dtnext_rules::gacha::Draw;

player_operation! { |uid, now|
    GachaAdvanced { pool_id: String, use_tkt: i64, item_id: Option<String> } [Ordinary] =>
        draw_advanced(&pool_id, use_tkt, Draw::Single(item_id.as_deref()));
    GachaTenAdvanced { pool_id: String, use_tkt: i64, item_list: Vec<(String, i64)> } [Ordinary] =>
        draw_advanced(&pool_id, use_tkt, Draw::Ten(&item_list));
}

player_operation! {
    GachaPoolDetail { pool_id: String, group_type: Option<i64> }
    [Skip] |worker, uid, now| {
        let gacha = worker.resources.gacha.clone();
        let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
        let pool = dtnext_rules::pool_detail(gacha.as_deref(), &mut player.player, &pool_id, now)?;
        Ok(ShardReply::plain(response::gacha_get_pool_detail_body(
            &serde_json::to_vec(&pool.detail)?,
            group_type.unwrap_or(0),
            pool.has_rate_up,
            player.take_delta_part().as_bytes(),
        )))
    }
}

player_operation! { |worker, uid, now|
    GachaChoosePoolUp { pool_id: String, choose_char: serde_json::Value } [Ordinary] => {
        let gacha = worker.resources.gacha.clone();
        worker.request(uid, now, OP_GACHA_CHOOSE_POOL_UP).commit_action(|staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let applied = dtnext_rules::choose_pool_up(
                gacha.as_deref(), package, &mut staged.player, &pool_id, &choose_char, now,
            )?;
            operation_info!(worker(gacha), pool = pool_id, applied, "choosePoolUp");
            Ok(ShardReply::plain(response::gacha_choose_pool_up_body(
                i64::from(!applied), staged.take_delta_part().as_bytes(),
            )))
        })
    }
    GachaFreeChar { pool_id: String } [Ordinary] => {
        worker.require_purchase_allowed(uid, &pool_id, true)?;
        let gacha = worker.resources.gacha.clone();
        worker.request(uid, now, OP_GACHA_FREE_CHAR).commit_events(|staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let outcome = dtnext_rules::gacha::claim_free_char_v4(
                &mut staged.player, package, gacha.as_deref(), now, &pool_id,
            )?;
            let items = match &outcome {
                Some(get) => serde_json::to_vec(&serde_json::json!([{
                    "type": "CHAR", "id": get.char_id, "count": 1, "charGet": get,
                }]))?,
                None => b"[]".to_vec(),
            };
            operation_info!(worker(gacha), pool = pool_id, claimed = outcome.is_some(), "getFreeChar");
            Ok(ShardReply::plain(response::gacha_get_free_char_body(
                i64::from(outcome.is_none()), &items, staged.take_delta_part().as_bytes(),
            )))
        })
    }
}
