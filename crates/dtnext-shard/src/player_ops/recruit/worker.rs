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
        self.commit_user_request_checked(uid, now, OP_RECRUIT_CANCEL, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let tags = {
                let player = &mut *staged;
                dtnext_rules::cancel_normal_gacha(
                    &mut player.player,
                    package,
                    now,
                    slot_id,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            tracing::info!(slot_id, tags = tags.len(), "cancelNormalGacha");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::cancel_normal_gacha_body(0, part.as_bytes())))
        })
    }

    pub(super) fn recruit_buy_slot(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_BUY_SLOT, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            dtnext_rules::buy_recruit_slot(&mut staged.player, package, slot_id, seed, None)?;
            tracing::info!(slot_id, "buyRecruitSlot");
            let player = &mut *staged;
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
        self.commit_user_request_checked(uid, now, OP_RECRUIT_NORMAL, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let start_record = {
                let player = &mut *staged;
                dtnext_rules::normal_gacha(
                    &mut player.player,
                    package,
                    now,
                    slot_id,
                    tag_list,
                    duration,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            tracing::info!(slot_id, duration, tags = start_record.tags.len(), "normalGacha");
            let player = &mut *staged;
            Ok(player.delta_reply(response::normal_gacha_body))
        })
    }

    pub(super) fn recruit_boost(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RECRUIT_BOOST, |staged, package| {
            {
                let player = &mut *staged;
                dtnext_rules::boost_normal_gacha(&mut player.player, package, now, slot_id)
                    .map_err(ShardError::from)?;
            }
            tracing::info!(slot_id, "boostNormalGacha");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::boost_normal_gacha_body(0, part.as_bytes())))
        })
    }

    pub(super) fn recruit_finish(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_RECRUIT_FINISH, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::finish_normal_gacha(
                    &mut player.player,
                    package,
                    now,
                    slot_id,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            tracing::info!(
                slot_id,
                char_id = outcome.char_get.char_id,
                is_new = outcome.char_get.is_new,
                "finishNormalGacha"
            );
            let items = PlayerWorker::granted_items_json(&outcome.char_get.items)?;
            let item_get: serde_json::Value =
                dtnext_json::from_slice(&items).unwrap_or(serde_json::Value::Null);
            let mut char_get = serde_json::Map::new();
            char_get.insert(
                "charInstId".to_string(),
                serde_json::json!(outcome.char_get.char_inst_id),
            );
            char_get.insert(
                "charId".to_string(),
                serde_json::json!(outcome.char_get.char_id),
            );
            char_get.insert(
                "isNew".to_string(),
                serde_json::json!(outcome.char_get.is_new),
            );
            char_get.insert("itemGet".to_string(), item_get);
            if let Some(potent) = outcome.char_get.potent {
                char_get.insert(
                    "potent".to_string(),
                    serde_json::json!({ "delta": potent.delta, "now": potent.now }),
                );
            }
            let char_get =
                serde_json::to_vec(&serde_json::Value::Object(char_get)).unwrap_or_default();
            // 本次招募首次点亮的累计型勋章（带奖励组才推）：官服在完成事件同一响应里弹 medalFinish，
            // 这里与 syncData 的 reward-group 口径一致；重放路径不发响应、不推。
            let push_message = if outcome.finished_medals.is_empty() {
                b"[]".to_vec()
            } else {
                serde_json::to_vec(&serde_json::json!([{
                    "path": "medalFinish",
                    "payload": { "idList": outcome.finished_medals },
                }]))
                .unwrap_or_else(|_| b"[]".to_vec())
            };
            let player = &mut *staged;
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
        self.commit_user_request_checked(uid, now, OP_RECRUIT_REFRESH_TAGS, |staged, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::recruit::refresh_normal_tags_at(
                    &mut player.player,
                    package,
                    slot_id,
                    now,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            let push = outcome.guaranteed_tag().map(|tag| {
                serde_json::json!([{
                    "path": "recruitOnlyChangeTag",
                    "payload": { "tagId": tag.to_string() }
                }])
                .to_string()
            });
            tracing::info!(slot_id, consumed = outcome.stock.is_some(), "refreshTags");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::refresh_tags_body(
                push.as_deref().map(str::as_bytes),
                part.as_bytes(),
            )))
        })
    }
}
