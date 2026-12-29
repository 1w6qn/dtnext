player_operation! { |uid, now|
    MailMeta {} [Ordinary] => mail_meta();
    MailList { mail_ids: Vec<i64>, sys_mail_ids: Vec<i64>, survey_mail_ids: Vec<String> } [Ordinary] =>
        mail_list(&mail_ids, &sys_mail_ids, &survey_mail_ids);
    MailReceive { mail_id: i64, mail_type: Option<String> } [Ordinary] =>
        mail_receive(mail_id, mail_type.as_deref());
    MailReceiveAll { mail_ids: Vec<i64>, sys_mail_ids: Vec<i64>, survey_mail_ids: Vec<String> } [Ordinary] =>
        mail_receive_all(&mail_ids, &sys_mail_ids, &survey_mail_ids);
    MailRemoveAll { mail_ids: Vec<i64>, sys_mail_ids: Vec<i64>, survey_mail_ids: Vec<String> } [Ordinary] =>
        mail_remove_all(&mail_ids, &sys_mail_ids, &survey_mail_ids);
}

player_operation! {
    MailCollectionSnapshot {}
    [Skip] |worker, uid, _now| worker.mail_collection_snapshot(uid)
}
