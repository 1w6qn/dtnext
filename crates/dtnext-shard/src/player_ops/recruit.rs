mod worker;

player_operation! {
    RecruitSync {}
    [Ordinary] |worker, uid, now| worker.recruit_sync(uid, now)
}

player_operation! {
    RecruitCancel { slot_id: i64 }
    [Ordinary] |worker, uid, now| worker.recruit_cancel(uid, now, slot_id)
}

player_operation! {
    RecruitBuySlot { slot_id: i64 }
    [Ordinary] |worker, uid, now| worker.recruit_buy_slot(uid, now, slot_id)
}

player_operation! {
    RecruitNormal { slot_id: i64, tag_list: Vec<i64>, duration: i64 }
    [Ordinary] |worker, uid, now| worker.recruit_normal(uid, now, slot_id, &tag_list, duration)
}

player_operation! {
    RecruitBoost { slot_id: i64 }
    [Ordinary] |worker, uid, now| worker.recruit_boost(uid, now, slot_id)
}

player_operation! {
    RecruitFinish { slot_id: i64 }
    [Ordinary] |worker, uid, now| worker.recruit_finish(uid, now, slot_id)
}

player_operation! {
    RecruitRefreshTags { slot_id: i64 }
    [Ordinary] |worker, uid, now| worker.recruit_refresh_tags(uid, now, slot_id)
}
