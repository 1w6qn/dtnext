//! 初代危机合约归档的准备态提交；新收据不复用旧 op200/201 的普通战斗解释。
use super::*;
use dtnext_rules::rune::{self, StartRequest};
use serde_json::{json, Map, Value};

impl ShardWorker {
    pub(super) fn rune_archive_start(
        &mut self,
        uid: &str,
        now: i64,
        request: &dtnext_contract::request::RuneStartBattleRequest,
    ) -> ShardResult {
        let tables = self.rune_archive.clone();
        let battle_id = training_battle_id(now, uid);
        self.commit_rune_archive(uid, now, |staged| {
            rune::battle_start(
                &mut staged.player,
                &tables,
                now,
                StartRequest {
                    stage_id: request.stage_id.as_deref(),
                    runes: request.rune.as_deref().unwrap_or_default(),
                    is_practice: request.is_practice.unwrap_or(false),
                    use_practice_ticket: request.use_practice_ticket.unwrap_or(false),
                    squad: &request.squad,
                    assist_friend: &request.assist_friend,
                    is_replay: request.is_replay.unwrap_or(false),
                },
                &battle_id,
            )
            .map_err(ShardError::from)?;
            let delta = staged.take_delta_part();
            let id =
                serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::rune_battle_start_body(
                0,
                &id,
                0,
                0,
                false,
                false,
                delta.as_bytes(),
            ))
        })
    }

    pub(super) fn rune_archive_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let tables = self.rune_archive.clone();
        self.commit_rune_archive(uid, now, |staged| {
            let out = rune::battle_finish(&mut staged.player, &tables, now, data)
                .map_err(ShardError::from)?;
            let delta = staged.take_delta_part();
            Self::tower_bytes(response::rune_battle_finish_body(
                out.result,
                0,
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"0",
                b"0",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                false,
                out.score,
                out.from,
                out.to,
                delta.as_bytes(),
            ))
        })
    }

    fn commit_rune_archive(
        &mut self,
        uid: &str,
        now: i64,
        action: impl FnOnce(&mut PlayerWorker) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(prepared, self.package.clone());
        let reply = action(&mut staged)?;
        let current = self
            .players
            .get_mut(uid)
            .expect("prepared rune archive player");
        let mut parts = Map::new();
        for key in ["activity", "dnExt"] {
            let value = staged.player.get(&[key]);
            if value != current.player.get(&[key]) {
                if let Some(value) = value {
                    parts.insert(key.to_string(), value);
                }
            }
        }
        if !parts.is_empty() {
            let payload = serde_json::to_vec(&json!({"runeArchiveVersion":1,"partitions":parts}))
                .map_err(|e| ShardError::internal(e.to_string()))?;
            let store = self
                .store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("符文归档需要可用的持久化日志"))?;
            store
                .append_checked(now, uid, persist::OP_RUNE_ARCHIVE_COMMIT, &payload)
                .map_err(anyhow_to_shard)?;
        }
        let current = self
            .players
            .get_mut(uid)
            .expect("prepared rune archive player");
        current.player = staged.player;
        current.cache = None;
        current.building_cache = None;
        Ok(reply)
    }
}

pub(super) fn replay(state: &mut PlayerState, payload: &Value) -> Result<()> {
    anyhow::ensure!(
        payload.get("runeArchiveVersion").and_then(Value::as_i64) == Some(1),
        "unknown rune archive receipt version"
    );
    let parts = payload
        .get("partitions")
        .and_then(Value::as_object)
        .context("missing rune archive partitions")?;
    anyhow::ensure!(
        parts.keys().all(|key| key == "activity" || key == "dnExt"),
        "invalid rune archive partition"
    );
    let mut prepared = state.fork();
    for (key, value) in parts {
        anyhow::ensure!(value.is_object(), "invalid rune archive partition shape");
        prepared.set_value(&[key], value.clone())?;
    }
    *state = prepared;
    Ok(())
}
