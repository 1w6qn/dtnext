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
