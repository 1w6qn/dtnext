pub mod rhodes_channel;
use crate::*;
use std::collections::BTreeSet;

impl ShardWorker {
    fn require_local_save(&self, uid: &str) -> ShardResult<()> {
        if !self.known_player(uid).map_err(anyhow_to_shard)? {
            return Err(ShardError {
                status: 404,
                body: Bytes::from_static(br#"{"code":404,"msg":"Local save not found"}"#),
            });
        }
        Ok(())
    }
}

player_operation! {
    BulletinSeen { read: Vec<String> } [Skip -> BTreeSet<String>] |worker, uid, now| {
        worker.require_local_save(uid)?;
        if read.is_empty() {
            let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
            Ok(dtnext_rules::web_portal::bulletin_seen(&mut player.player, read)?)
        } else {
            worker.request(uid, now, persist::OP_LOCAL_BULLETIN)
                .require_store("本地公告已读")
                .commit_action(|staged, _| Ok(dtnext_rules::web_portal::bulletin_seen(&mut staged.player, read)?))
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
        worker.require_local_save(uid)?;
        let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
        Ok(crate::economy::gacha::read_history(&mut player.player)?)
    }
}
