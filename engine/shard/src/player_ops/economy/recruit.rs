use crate::*;
use crate::persist::{OP_RECRUIT_FINISH, OP_RECRUIT_REFRESH_TAGS};

player_rules! { |now, player|
    RecruitSync(_req: SyncNormalGachaRequest) [commit_action OP_RECRUIT_SYNC]
        |package| changed = dtnext_rules::sync_normal_gacha(package, now, rand::random())
        log(worker(recruit), changed, "syncNormalGacha") => recruit_sync_normal_gacha_body;
    RecruitCancel(req: CancelNormalGachaRequest) [commit_action OP_RECRUIT_CANCEL]
        |package: "内容包未加载，无法处理招募请求"| tags = dtnext_rules::cancel_normal_gacha(package, now, req.slot_id, rand::random())
        log(worker(recruit), slot_id = req.slot_id, tags = tags.len(), "cancelNormalGacha") => recruit_cancel_normal_gacha_body;
    RecruitBuySlot(req: BuyRecruitSlotRequest) [commit_action OP_RECRUIT_BUY_SLOT]
        |package: "内容包未加载，无法处理招募请求"| _ = dtnext_rules::buy_recruit_slot(package, req.slot_id, rand::random())
        log(worker(recruit), slot_id = req.slot_id, "buyRecruitSlot") => recruit_buy_recruit_slot_body;
    RecruitNormal { slot_id: i64, tag_list: Vec<i64>, duration: i64 } [commit_action OP_RECRUIT_NORMAL]
        |package: "内容包未加载，无法处理招募请求"| tags = dtnext_rules::normal_gacha(package, now, slot_id, &tag_list, duration, rand::random())
        log(worker(recruit), slot_id, duration, tags = tags.len(), "normalGacha") => recruit_normal_gacha_body;
    RecruitBoost { slot_id: i64 } [commit_action OP_RECRUIT_BOOST]
        |package| _ = dtnext_rules::boost_normal_gacha(package, now, slot_id)
        log(worker(recruit), slot_id, "boostNormalGacha") => recruit_boost_normal_gacha_body;
}

player_operation! { |uid, now|
    RecruitFinish { slot_id: i64 } [Ordinary] =>
        request(OP_RECRUIT_FINISH).commit_events(|player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let outcome = dtnext_rules::finish_normal_gacha(
                &mut player.player, package, now, slot_id, rand::random(),
            )?;
            operation_info!(worker(recruit),
                slot_id,
                char_id = outcome.char_get.char_id,
                is_new = outcome.char_get.is_new,
                "finishNormalGacha"
            );
            let char_get = serde_json::to_vec(&outcome.char_get)?;
            let medals = crate::activities::push::medal_finish(&outcome.finished_medals);
            let push_message = serde_json::to_vec(medals.as_slice())?;
            Ok(player.delta_reply(|delta| response::recruit_finish_normal_gacha_body(&char_get, &push_message, delta)))
        });
    RecruitRefreshTags { slot_id: i64 } [Ordinary] =>
        request(OP_RECRUIT_REFRESH_TAGS).commit_action(|player, package| {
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
            operation_info!(worker(recruit), slot_id, consumed = outcome.stock.is_some(), "refreshTags");
            Ok(player.delta_reply(|delta| response::recruit_refresh_tags_body(push.as_deref().map(str::as_bytes), delta)))
        });
}
