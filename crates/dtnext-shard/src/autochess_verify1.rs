use dtnext_rules::autochess_verify1;
use serde_json::{Value, json};

use super::{
    ShardError, ShardReply, ShardResult, ShardWorker, persist, random_battle_id,
};

impl ShardWorker {
    pub(super) fn autochess_verify1_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        if action == "assistCandidate" {
            let package = self
                .resources
                .package
                .clone()
                .ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
            let Some(player) = self.find_player_mut(uid)? else {
                return Ok(ShardReply::plain(b"null".to_vec()));
            };
            let value =
                autochess_verify1::assist_candidate(&mut player.player, &package, uid, now, args)?;
            return ShardReply::json(&value);
        }
        self.request(uid, now, persist::OP_AUTOCHESS_VERIFY1)
            .commit_package("卫戍协议内容包不可用", |player, package| {
                let battle_id = if action == "battleStart" {
                    random_battle_id()
                } else {
                    String::new()
                };
                let seed = if action == "startGame" {
                    rand::random()
                } else {
                    0
                };
                let mut reply = autochess_verify1::execute(
                    &mut player.player,
                    package,
                    now,
                    action,
                    args,
                    seed,
                    &battle_id,
                )?;
                if reply.get("pushMessage").is_none() {
                    reply["pushMessage"] = json!([]);
                }
                ShardReply::json_with_delta(
                    &reply,
                    &mut player.player,
                    &[&["activity", autochess_verify1::FAMILY, autochess_verify1::ID]],
                    "无效的卫戍协议响应",
                )
            })
    }
}
