mod worker;

player_operation! { |uid, now|
    RecruitSync {} [Ordinary] => recruit_sync();
    RecruitCancel { slot_id: i64 } [Ordinary] => recruit_cancel(slot_id);
    RecruitBuySlot { slot_id: i64 } [Ordinary] => recruit_buy_slot(slot_id);
    RecruitNormal { slot_id: i64, tag_list: Vec<i64>, duration: i64 } [Ordinary] =>
        recruit_normal(slot_id, &tag_list, duration);
    RecruitBoost { slot_id: i64 } [Ordinary] => recruit_boost(slot_id);
    RecruitFinish { slot_id: i64 } [Ordinary] => recruit_finish(slot_id);
    RecruitRefreshTags { slot_id: i64 } [Ordinary] => recruit_refresh_tags(slot_id);
}
