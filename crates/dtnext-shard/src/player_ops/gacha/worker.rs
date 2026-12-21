use crate::*;
use crate::persist::{OP_GACHA_CHOOSE_POOL_UP, OP_GACHA_FREE_CHAR};

impl ShardWorker {
    pub(super) fn gacha_pool_detail(
        &mut self,
        uid: &str,
        pool_id: &str,
        group_type: Option<i64>,
    ) -> ShardResult {
        let gacha = self.resources.gacha.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let pool = dtnext_rules::pool_detail(gacha.as_deref(), &mut player.player, pool_id)?;
        Ok(ShardReply::plain(response::get_pool_detail_body(
            &serde_json::to_vec(&pool.detail)?,
            group_type.unwrap_or(0),
            pool.has_rate_up,
            player.take_delta_part().as_bytes(),
        )))
    }

    pub(super) fn gacha_choose_pool_up(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        choose_char: &serde_json::Value,
    ) -> ShardResult {
        let gacha = self.resources.gacha.clone();
        self.commit_user_request_checked(uid, now, OP_GACHA_CHOOSE_POOL_UP, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let applied = dtnext_rules::choose_pool_up(
                gacha.as_deref(), package, &mut staged.player, pool_id, choose_char, now,
            )?;
            tracing::info!(pool = pool_id, applied, "choosePoolUp");
            Ok(ShardReply::plain(response::choose_pool_up_body(
                i64::from(!applied),
                staged.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn gacha_free_char(&mut self, uid: &str, now: i64, pool_id: &str) -> ShardResult {
        self.require_purchase_allowed(uid, pool_id, true)?;
        let gacha = self.resources.gacha.clone();
        self.commit_event_request(uid, now, OP_GACHA_FREE_CHAR, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let outcome = dtnext_rules::gacha::claim_free_char_v4(
                &mut staged.player, package, gacha.as_deref(), now, pool_id,
            )?;
            let items = match &outcome {
                Some(get) => serde_json::to_vec(&serde_json::json!([{
                    "type": "CHAR", "id": get.char_id, "count": 1, "charGet": get,
                }]))?,
                None => b"[]".to_vec(),
            };
            tracing::info!(pool = pool_id, claimed = outcome.is_some(), "getFreeChar");
            Ok(ShardReply::plain(response::get_free_char_body(
                i64::from(outcome.is_none()),
                &items,
                staged.take_delta_part().as_bytes(),
            )))
        })
    }
}
