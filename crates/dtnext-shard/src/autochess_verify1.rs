use dtnext_rules::autochess_verify1;
use serde_json::{Value, json};

use super::{
    ShardError, ShardResult, ShardWorker, anyhow_to_shard, persist, random_battle_id, response,
};

impl ShardWorker {
    pub(super) fn refresh_autochess_verify1(
        &mut self,
        uid: &str,
        now: i64,
    ) -> Result<(), ShardError> {
        if !self
            .resources
            .package
            .as_deref()
            .is_some_and(|package| autochess_verify1::reward_open(package, now))
        {
            return Ok(());
        }
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_AUTOCHESS_VERIFY1,
            |player, package| {
                if let Some(package) = package {
                    autochess_verify1::refresh(&mut player.player, package, now)?;
                }
                Self::tower_bytes(Vec::new())
            },
        )?;
        Ok(())
    }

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
            if !self.players.contains_key(uid) {
                let known = self
                    .store
                    .as_ref()
                    .map(|store| store.has_player(uid))
                    .transpose()
                    .map_err(anyhow_to_shard)?
                    .unwrap_or(false);
                if !known {
                    return Self::tower_bytes(b"null".to_vec());
                }
            }
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let value =
                autochess_verify1::assist_candidate(&mut player.player, &package, uid, now, args)?;
            return Self::tower_bytes(encode(&value)?);
        }
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_AUTOCHESS_VERIFY1,
            |player, package| {
                let package =
                    package.ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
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
                let delta = player.take_delta_part_with_forced(&[&[
                    "activity",
                    autochess_verify1::FAMILY,
                    autochess_verify1::ID,
                ]]);
                reply["playerDataDelta"] =
                    serde_json::from_str(&format!("{{{delta}}}")).map_err(json_error)?;
                Self::tower_bytes(encode(&reply)?)
            },
        )
    }

    pub(super) fn autochess_verify1_claim(
        &mut self,
        uid: &str,
        now: i64,
        milestone_id: Option<&str>,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_AUTOCHESS_VERIFY1,
            |player, package| {
                let package =
                    package.ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
                let out = autochess_verify1::claim_milestones(
                    &mut player.player,
                    package,
                    now,
                    milestone_id,
                )?;
                let push = (!out.medals.is_empty())
                    .then(|| {
                        encode(&[json!({"path":"medalFinish","payload":{"idList":out.medals}})])
                    })
                    .transpose()?;
                let items = encode(&out.items)?;
                let delta = player.take_delta_part();
                let body = if milestone_id.is_some() {
                    response::activity_reward_milestone_body(
                        &items,
                        push.as_deref(),
                        delta.as_bytes(),
                    )
                } else {
                    response::activity_reward_all_milestone_body(
                        &encode(&out.milestones)?,
                        &items,
                        push.as_deref(),
                        delta.as_bytes(),
                    )
                };
                Self::tower_bytes(body)
            },
        )
    }
}

fn encode<T: serde::Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
