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
