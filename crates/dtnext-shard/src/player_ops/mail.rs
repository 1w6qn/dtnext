/// 邮件附件入账条目（reactor → shard；与 rules::RewardBundle 同形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailGrantItem {
    pub id: String,
    pub count: i64,
    pub item_type: String,
}

player_operation! {
    MailGrantItems {
        items: Vec<MailGrantItem>,
        /// receiveAllMail 省略响应中的 result 字段。
        all: bool,
    }
    [Ordinary] |worker, uid, now| worker.mail_grant_items(uid, now, &items, all)
}

player_operation! {
    MailMeta {}
    [Ordinary] |worker, uid, now| worker.mail_meta(uid, now)
}

player_operation! {
    MailList { mail_ids: Vec<i64>, sys_mail_ids: Vec<i64>, survey_mail_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.mail_list(uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids)
}

player_operation! {
    MailReceive { mail_id: i64, mail_type: Option<String> }
    [Ordinary] |worker, uid, now| worker.mail_receive(uid, now, mail_id, mail_type.as_deref())
}

player_operation! {
    MailReceiveAll { mail_ids: Vec<i64>, sys_mail_ids: Vec<i64>, survey_mail_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.mail_receive_all(uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids)
}

player_operation! {
    MailRemoveAll { mail_ids: Vec<i64>, sys_mail_ids: Vec<i64>, survey_mail_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.mail_remove_all(uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids)
}

player_operation! {
    MailCollectionSnapshot {}
    [Skip] |worker, uid, _now| worker.mail_collection_snapshot(uid)
}
