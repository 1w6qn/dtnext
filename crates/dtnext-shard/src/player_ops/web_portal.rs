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
