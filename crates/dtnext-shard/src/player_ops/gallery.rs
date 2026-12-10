player_operation! {
    GalleryCommand {
        action: String,
        args: serde_json::Value,
        thumbnail: Option<String>,
        origin: String,
    }
    [Skip] |worker, uid, now| worker.gallery_command(uid, now, &action, &args, thumbnail, &origin)
}

player_operation! {
    GalleryThumbnail { leaf_id: String, version: i64 }
    [Skip] |worker, uid, _now| worker.gallery_thumbnail(uid, &leaf_id, version)
}
