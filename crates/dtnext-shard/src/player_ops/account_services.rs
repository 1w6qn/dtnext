pub mod web_portal {
    use crate::*;
    use std::collections::BTreeSet;
    player_operation! {
        BulletinSeen { read: Vec<String> } [Skip -> BTreeSet<String>] |worker, uid, now| {
            if !worker.known_player(uid).map_err(anyhow_to_shard)? {
                return Err(ShardError { status:404, body: bytes::Bytes::from_static(br#"{"code":404,"msg":"Local save not found"}"#) });
            }
            if read.is_empty() {
                let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
                Ok(dtnext_rules::web_portal::bulletin_seen(&mut player.player, read)?)
            } else {
                worker.commit_required_request(uid, now, persist::OP_LOCAL_BULLETIN, dtnext_store::wal::AppendDurability::Flush,
                    "本地公告已读", |staged, _| Ok(dtnext_rules::web_portal::bulletin_seen(&mut staged.player, read)?))
            }
        }
    }
    player_operation! {
        PortalAccount {} [Skip -> bool] |worker, uid, _now| {
            worker.known_player(uid).map_err(anyhow_to_shard)
        }
    }
    player_operation! {
        GachaHistory {} [Skip -> Vec<serde_json::Value>] |worker, uid, _now| {
            if !worker.known_player(uid).map_err(anyhow_to_shard)? {
                return Err(ShardError { status:404, body: bytes::Bytes::from_static(br#"{"code":404,"msg":"Local save not found"}"#) });
            }
            let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
            Ok(crate::advanced_gacha::read_history(&mut player.player)?)
        }
    }
}

pub mod rhodes_channel {
    use crate::*;
    use dtnext_rules::rhodes_channel::{self as rules, Change, ChannelProgress};

    player_operation! {
        ChannelState { change: Option<Change> } [Skip -> ChannelProgress] |worker, uid, now| {
            if !worker.known_player(uid).map_err(anyhow_to_shard)? {
                return Err(ShardError { status:404, body: bytes::Bytes::from_static(br#"{"code":404,"msg":"Local save not found"}"#) });
            }
            if let Some(change) = change {
                worker.commit_required_request(uid, now, persist::OP_RHODES_CHANNEL, dtnext_store::wal::AppendDurability::Flush,
                    "动态频道需要存档日志", |staged, _| Ok(rules::apply(&mut staged.player, change)?))
            } else {
                let staged = worker.player_mut(uid).map_err(anyhow_to_shard)?;
                Ok(rules::read(&mut staged.player)?)
            }
        }
    }
}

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
