use super::*;
use sha2::{Digest, Sha256};

impl FinishEntry<'_> {
    pub(super) fn receipt_key(&self, data: &str) -> Option<String> {
        (!self.continuing && self.act24_id.is_none())
            .then(|| format!("{:x}", Sha256::digest(data.as_bytes())))
    }

    fn accepts(&self, pending: &Value) -> bool {
        let stage = pending.get("stageId").and_then(Value::as_str);
        pending
            .get("entry")
            .and_then(Value::as_str)
            .is_none_or(|entry| entry == "quest")
            && !(self.continuing && pending.get("multipleTimes").is_some())
            && pending
                .pointer("/act24side/activityId")
                .and_then(Value::as_str)
                == self.act24_id
            && !stage.is_some_and(|stage| stage.starts_with("mem_"))
            && (!self.lone_trail
                || stage.is_some_and(dtnext_rules::act25side::content::stage_belongs))
    }

    pub(super) fn remember_receipt(
        &self,
        state: &mut PlayerState,
        reply: &reply::FinishReply,
        key: &str,
    ) -> Result<(), ShardError> {
        let delta = state.fork().take_delta_fields(&[]);
        let bytes = reply.body(None, &delta);
        let body =
            String::from_utf8(bytes).map_err(|error| ShardError::internal(error.to_string()))?;
        dtnext_rules::ext::ext_set(
            state,
            &["battle", "pendingBattle", "finishReceipt"],
            serde_json::json!({ "key": key, "body": body, "loneTrail": self.lone_trail }),
        )?;
        Ok(())
    }
}

impl ShardWorker {
    pub(super) fn quest_finish_submission(
        &mut self,
        uid: &str,
        entry: &FinishEntry<'_>,
        data: &str,
        receipt_key: Option<&str>,
    ) -> Result<ControlFlow<ShardReply, Option<continuous::Round>>, ShardError> {
        use continuous::Submission;

        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(key) = receipt_key {
            if let Some(reply) = cached_finish(player, key, entry.lone_trail)? {
                return Ok(ControlFlow::Break(reply));
            }
        }
        if dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"])
            .is_some_and(|pending| !entry.accepts(&pending))
        {
            return self.reject_quest_finish(uid, entry).map(ControlFlow::Break);
        }
        let reply = match continuous::submission(&mut player.player, data, entry.continuing)? {
            Submission::Standard => return Ok(ControlFlow::Continue(None)),
            Submission::Current(round) => return Ok(ControlFlow::Continue(Some(round))),
            Submission::RetryContinue(receipt, delta) => self.quest_continue_reply(
                uid,
                &receipt.battle_id,
                receipt.ap_fail_return,
                delta.as_deref(),
            ),
            Submission::RetryFinish(outcome, delta) => {
                let reply = reply::FinishReply::prepare(entry, None, &outcome)?;
                let part = self.quest_reply_delta(uid, delta.as_deref());
                Ok(ShardReply::plain(reply.body(None, &part)))
            }
            Submission::Rejected => self.reject_quest_finish(uid, entry),
        };
        reply.map(ControlFlow::Break)
    }
}

fn cached_finish(
    player: &mut PlayerWorker,
    key: &str,
    lone_trail: bool,
) -> Result<Option<ShardReply>, ShardError> {
    let Some(cached) = dtnext_rules::ext::ext_get(
        &mut player.player,
        &["battle", "pendingBattle", "finishReceipt"],
    )
    .filter(|cached| {
        cached["key"].as_str() == Some(key) && cached["loneTrail"].as_bool() == Some(lone_trail)
    }) else {
        return Ok(None);
    };
    battle_receipt(player, &cached).map(Some)
}

pub(crate) fn battle_receipt(player: &mut PlayerWorker, cached: &Value) -> ShardResult {
    let reply = cached["body"]
        .as_str()
        .ok_or_else(|| ShardError::internal("战斗回执无效"))?;
    let mut body: Value =
        dtnext_json::from_str(reply)?;
    let bytes = if cached_delta_current(&mut player.player, &body["playerDataDelta"]) {
        reply.as_bytes().to_vec()
    } else {
        // 奖励保留原回执，只替换已过期的绝对值增量。
        let mut candidate = player.player.fork();
        body["playerDataDelta"] =
            dtnext_json::from_str(&format!("{{{}}}", candidate.take_delta_fields(&[])))?;
        let bytes = serde_json::to_vec(&body)?;
        player.player = candidate;
        bytes
    };
    Ok(ShardReply::plain(bytes))
}

// 战斗重试可以返回原奖励；只有仍吻合当前存档的绝对值补丁才能重发。
pub(super) fn cached_delta_current(
    state: &mut dtnext_state::PlayerState,
    delta: &serde_json::Value,
) -> bool {
    fn matches_patch<'a>(
        state: &mut dtnext_state::PlayerState,
        path: &mut Vec<&'a str>,
        patch: &'a Value,
        deleted: bool,
    ) -> bool {
        if let Some(map) = patch.as_object() {
            if !deleted && map.is_empty() && !path.is_empty() {
                return state.get(path).as_ref() == Some(patch);
            }
            return map.iter().all(|(key, value)| {
                path.push(key);
                let ok = matches_patch(state, path, value, deleted);
                path.pop();
                ok
            });
        }
        if deleted {
            return patch.as_array().is_some_and(|keys| {
                keys.iter().all(|key| {
                    let Some(key) = key.as_str() else {
                        return false;
                    };
                    path.push(key);
                    let absent = state.get(path).is_none();
                    path.pop();
                    absent
                })
            });
        }
        !path.is_empty() && state.get(path).as_ref() == Some(patch)
    }

    let mut path = Vec::new();
    delta["modified"].is_object()
        && delta["deleted"].is_object()
        && matches_patch(state, &mut path, &delta["modified"], false)
        && matches_patch(state, &mut path, &delta["deleted"], true)
}
