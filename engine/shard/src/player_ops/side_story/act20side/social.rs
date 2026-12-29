use dtnext_rules::act20side;

use crate::{ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn act20side_exhibition_profile(
        &mut self,
        uid: &str,
        id: &str,
        now: i64,
    ) -> ShardResult {
        if self.store.is_none() {
            return Ok(ShardReply::plain(b"null".to_vec()));
        }
        let Some(package) = self.resources.package.clone() else {
            return Ok(ShardReply::plain(b"null".to_vec()));
        };
        let Some(player) = self.find_player_mut(uid)? else {
            return Ok(ShardReply::plain(b"null".to_vec()));
        };
        let profile =
            act20side::exhibition_profile(&mut player.player, &package, uid, id, now);
        ShardReply::json(&profile)
    }
}
