use crate::*;
use crate::persist::{
    OP_GACHA_CHOOSE_POOL_UP, OP_GACHA_FREE_CHAR,
};

impl ShardWorker {
    pub(crate) fn char_get_json(outcome: &dtnext_rules::CharGetOutcome) -> serde_json::Value {
        let mut result = serde_json::json!({
            "charId": outcome.char_id,
            "charInstId": outcome.char_inst_id,
            "isNew": outcome.is_new,
            "itemGet": outcome.items,
        });
        if let Some(potent) = &outcome.potent {
            result["potent"] = serde_json::json!({"delta": potent.delta, "now": potent.now});
        }
        result
    }

    pub(super) fn gacha_pool_detail(
        &mut self,
        uid: &str,
        pool_id: &str,
        group_type: Option<i64>,
    ) -> ShardResult {
        if !matches!(group_type.unwrap_or(0), 0..=4) {
            return Err(ShardError::from(dtnext_rules::RuleError::bad_request(
                "未知卡池详情分组",
            )));
        }
        let gacha = self.resources.gacha.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let detail = dtnext_rules::pool_detail(gacha.as_deref(), &mut player.player, pool_id)
            .map_err(ShardError::from)?;
        let has_rate_up =
            dtnext_rules::gacha::pool_has_rate_up(gacha.as_deref(), &mut player.player, pool_id)
                .map_err(ShardError::from)?;
        let part = player.take_delta_part();
        let body =
            serde_json::to_vec(&detail)?;
        Ok(ShardReply::plain(response::get_pool_detail_body(
            &body,
            group_type.unwrap_or(0),
            has_rate_up,
            part.as_bytes(),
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
            let applied = {
                let player = &mut *staged;
                dtnext_rules::choose_pool_up(
                    gacha.as_deref(),
                    package,
                    &mut player.player,
                    pool_id,
                    choose_char,
                    now,
                )
                .map_err(ShardError::from)?
            };
            tracing::info!(pool = pool_id, applied, "choosePoolUp");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::choose_pool_up_body(
                if applied { 0 } else { 1 },
                part.as_bytes(),
            )))
        })
    }

    pub(super) fn gacha_free_char(&mut self, uid: &str, now: i64, pool_id: &str) -> ShardResult {
        self.require_purchase_allowed(uid, pool_id, true)?;
        let gacha = self.resources.gacha.clone();
        self.commit_event_request(uid, now, OP_GACHA_FREE_CHAR, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::gacha::claim_free_char_v4(
                    &mut player.player,
                    package,
                    gacha.as_deref(),
                    now,
                    pool_id,
                )
                .map_err(ShardError::from)?
            };
            let result = if outcome.is_some() { 0 } else { 1 };
            let items = match &outcome {
                Some(get) => {
                    let char_get = Self::char_get_json(get);
                    serde_json::to_vec(&serde_json::json!([{
                        "type": "CHAR", "id": get.char_id, "count": 1, "charGet": char_get,
                    }]))?
                }
                None => b"[]".to_vec(),
            };
            tracing::info!(pool = pool_id, claimed = outcome.is_some(), "getFreeChar");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::get_free_char_body(
                result,
                &items,
                part.as_bytes(),
            )))
        })
    }
}
