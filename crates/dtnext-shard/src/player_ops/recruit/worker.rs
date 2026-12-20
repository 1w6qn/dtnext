use crate::*;
use crate::persist::{
    OP_RECRUIT_BOOST, OP_RECRUIT_BUY_SLOT, OP_RECRUIT_CANCEL, OP_RECRUIT_FINISH, OP_RECRUIT_NORMAL,
    OP_RECRUIT_REFRESH_TAGS, OP_RECRUIT_SYNC,
};

impl ShardWorker {
    pub(super) fn recruit_sync(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_SYNC, |player, package| {
            let changed = dtnext_rules::sync_normal_gacha(
                &mut player.player,
                package,
                now,
                rand::random(),
            )?;
            tracing::info!(changed, "syncNormalGacha");
            Ok(player.delta_reply(response::sync_normal_gacha_body))
        })
    }

    pub(super) fn recruit_cancel(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_CANCEL, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let tags = dtnext_rules::cancel_normal_gacha(
                &mut player.player, package, now, slot_id, rand::random(),
            )?;
            tracing::info!(slot_id, tags = tags.len(), "cancelNormalGacha");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::cancel_normal_gacha_body(0, part.as_bytes())))
        })
    }

    pub(super) fn recruit_buy_slot(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_BUY_SLOT, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            dtnext_rules::buy_recruit_slot(&mut player.player, package, slot_id, rand::random())?;
            tracing::info!(slot_id, "buyRecruitSlot");
            Ok(player.delta_reply(response::buy_recruit_slot_body))
        })
    }

    pub(super) fn recruit_normal(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: i64,
        tag_list: &[i64],
        duration: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_NORMAL, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let tags = dtnext_rules::normal_gacha(
                &mut player.player, package, now, slot_id, tag_list, duration, rand::random(),
            )?;
            tracing::info!(slot_id, duration, tags = tags.len(), "normalGacha");
            Ok(player.delta_reply(response::normal_gacha_body))
        })
    }

    pub(super) fn recruit_boost(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_BOOST, |player, package| {
            dtnext_rules::boost_normal_gacha(&mut player.player, package, now, slot_id)?;
            tracing::info!(slot_id, "boostNormalGacha");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::boost_normal_gacha_body(0, part.as_bytes())))
        })
    }

    pub(super) fn recruit_finish(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_RECRUIT_FINISH, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let outcome = dtnext_rules::finish_normal_gacha(
                &mut player.player, package, now, slot_id, rand::random(),
            )?;
            tracing::info!(
                slot_id,
                char_id = outcome.char_get.char_id,
                is_new = outcome.char_get.is_new,
                "finishNormalGacha"
            );
            let char_get = serde_json::to_vec(&Self::char_get_json(&outcome.char_get))?;
            let push_message = if outcome.finished_medals.is_empty() {
                b"[]".to_vec()
            } else {
                serde_json::to_vec(&serde_json::json!([{
                    "path": "medalFinish",
                    "payload": { "idList": outcome.finished_medals },
                }]))?
            };
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::finish_normal_gacha_body(
                0,
                &char_get,
                &push_message,
                part.as_bytes(),
            )))
        })
    }

    pub(crate) fn refresh_recruit_only(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !dtnext_rules::recruit::recruit_only_entry_open(&package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_RECRUIT_ONLY, |player, _| {
            dtnext_rules::recruit::refresh_recruit_only(&mut player.player, &package, now)?;
            Ok(())
        })
    }

    pub(super) fn recruit_refresh_tags(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_REFRESH_TAGS, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let outcome = dtnext_rules::recruit::refresh_normal_tags_at(
                &mut player.player, package, slot_id, now, rand::random(),
            )?;
            let push = outcome.guaranteed_tag().map(|tag| {
                serde_json::json!([{
                    "path": "recruitOnlyChangeTag",
                    "payload": { "tagId": tag.to_string() }
                }])
                .to_string()
            });
            tracing::info!(slot_id, consumed = outcome.stock.is_some(), "refreshTags");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::refresh_tags_body(
                push.as_deref().map(str::as_bytes),
                part.as_bytes(),
            )))
        })
    }
}
