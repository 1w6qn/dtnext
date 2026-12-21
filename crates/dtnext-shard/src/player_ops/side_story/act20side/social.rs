use dtnext_rules::act20side;

use crate::{anyhow_to_shard, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn act20side_exhibition_profile(
        &mut self,
        uid: &str,
        id: &str,
        now: i64,
    ) -> ShardResult {
        let Some(store) = self.store.as_ref() else {
            return Ok(ShardReply::plain(b"null".to_vec()));
        };
        let Some(package) = self.resources.package.clone() else {
            return Ok(ShardReply::plain(b"null".to_vec()));
        };
        if !self.players.contains_key(uid) && !store.has_player(uid).map_err(anyhow_to_shard)? {
            return Ok(ShardReply::plain(b"null".to_vec()));
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let profile = act20side::exhibition_profile(&mut player.player, &package, uid, id, now);
        let bytes = serde_json::to_vec(&profile)?;
        Ok(ShardReply::plain(bytes))
    }
}
