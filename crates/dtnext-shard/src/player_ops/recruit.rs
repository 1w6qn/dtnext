use crate::*;
use crate::persist::{OP_RECRUIT_FINISH, OP_RECRUIT_REFRESH_TAGS};

player_rules! { |now, player|
    RecruitSync(_req: SyncNormalGachaRequest) [user OP_RECRUIT_SYNC]
        |package| changed = dtnext_rules::sync_normal_gacha(package, now, rand::random())
        log(worker, changed, "syncNormalGacha") => sync_normal_gacha_body;
    RecruitCancel(req: CancelNormalGachaRequest) [user OP_RECRUIT_CANCEL]
        |package: "内容包未加载，无法处理招募请求"| tags = dtnext_rules::cancel_normal_gacha(package, now, req.slot_id, rand::random())
        log(worker, slot_id = req.slot_id, tags = tags.len(), "cancelNormalGacha") => cancel_normal_gacha_body(0);
    RecruitBuySlot(req: BuyRecruitSlotRequest) [user OP_RECRUIT_BUY_SLOT]
        |package: "内容包未加载，无法处理招募请求"| _ = dtnext_rules::buy_recruit_slot(package, req.slot_id, rand::random())
        log(worker, slot_id = req.slot_id, "buyRecruitSlot") => buy_recruit_slot_body;
    RecruitNormal { slot_id: i64, tag_list: Vec<i64>, duration: i64 } [user OP_RECRUIT_NORMAL]
        |package: "内容包未加载，无法处理招募请求"| tags = dtnext_rules::normal_gacha(package, now, slot_id, &tag_list, duration, rand::random())
        log(worker, slot_id, duration, tags = tags.len(), "normalGacha") => normal_gacha_body;
    RecruitBoost { slot_id: i64 } [user OP_RECRUIT_BOOST]
        |package| _ = dtnext_rules::boost_normal_gacha(package, now, slot_id)
        log(worker, slot_id, "boostNormalGacha") => boost_normal_gacha_body(0);
}

player_operation! { |uid, now|
    RecruitFinish { slot_id: i64 } [Ordinary] =>
        commit_event_request(OP_RECRUIT_FINISH, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let outcome = dtnext_rules::finish_normal_gacha(
                &mut player.player, package, now, slot_id, rand::random(),
            )?;
            operation_info!(worker,
                slot_id,
                char_id = outcome.char_get.char_id,
                is_new = outcome.char_get.is_new,
                "finishNormalGacha"
            );
            let char_get = serde_json::to_vec(&outcome.char_get)?;
            let medals = crate::activities::push::medal_finish(&outcome.finished_medals);
            let push_message = serde_json::to_vec(medals.as_slice())?;
            Ok(player.delta_reply(|delta| response::finish_normal_gacha_body(0, &char_get, &push_message, delta)))
        });
    RecruitRefreshTags { slot_id: i64 } [Ordinary] =>
        commit_user_request_checked(OP_RECRUIT_REFRESH_TAGS, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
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
            operation_info!(worker, slot_id, consumed = outcome.stock.is_some(), "refreshTags");
            Ok(player.delta_reply(|delta| response::refresh_tags_body(push.as_deref().map(str::as_bytes), delta)))
        });
}

impl ShardWorker {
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
}
