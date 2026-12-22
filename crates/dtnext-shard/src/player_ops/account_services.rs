pub mod gallery {
    pub enum GalleryUpdate {
        FirstRewards,
        ChangeSquad {
            squad: Option<Vec<Option<String>>>,
        },
        CollectionRewards {
            set_id: Option<String>,
            mission_id: Option<String>,
        },
        SaveMagazine {
            magazine: serde_json::Value,
            thumbnail: Option<String>,
        },
    }

    player_operation! {
        impl GalleryUpdate [Skip]
        |worker, uid, now, update| worker.gallery_update(uid, now, update)
    }

    player_operation! {
        GalleryThumbnailUrls { id_list: Vec<String>, origin: String }
        [Skip] |worker, uid, now| worker.gallery_thumbnail_urls(uid, now, id_list, &origin)
    }

    player_operation! {
        GalleryThumbnail { leaf_id: String, version: i64 }
        [Skip] |worker, uid, _now| worker.gallery_thumbnail(uid, &leaf_id, version)
    }
}

pub mod mail {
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
}
