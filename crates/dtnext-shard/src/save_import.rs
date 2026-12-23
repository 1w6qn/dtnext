use anyhow::ensure;
use dtnext_ops::control::{SaveImport, SaveImportMode};
use serde_json::Value;

use crate::{PlayerState, ShardWorker};

pub enum SaveImportError {
    Invalid(&'static str),
    Conflict(&'static str),
    OutcomeUnknown,
    Storage(anyhow::Error),
}

impl From<anyhow::Error> for SaveImportError {
    fn from(err: anyhow::Error) -> Self {
        if err.is::<dtnext_store::wal::CommitOutcomeUnknown>() {
            Self::OutcomeUnknown
        } else {
            Self::Storage(err)
        }
    }
}

const INVALID_SAVE_UID: &str = "目标 UID 必须为 1 至 64 个非控制字符";

fn valid_save_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.chars().count() <= 64 && !uid.chars().any(char::is_control)
}

impl ShardWorker {
    /// Apply a standard template once. Existing accounts always load their persisted state.
    pub(super) fn control_prepare_player_template(
        &mut self,
        uid: &str,
        template: dtnext_rules::SaveTemplate,
        now: i64,
    ) -> anyhow::Result<bool> {
        ensure!(valid_save_uid(uid), INVALID_SAVE_UID);
        ensure!(self.store.is_some(), "A desktop player template requires persistent storage");
        if self.known_player(uid)? {
            return Ok(false);
        }

        let package = self.resources.package.as_deref();
        let same_release = self.resources.shop_release_match == Some(true);
        let shop = same_release.then_some(self.resources.shop.as_ref());
        let event_shop = same_release.then_some(self.resources.template_shop.as_ref());
        let mut state =
            dtnext_rules::save_template_with_shop_tables(template, package, shop, event_shop, now)?;
        let repaired = dtnext_rules::save_repair::initial_snapshot(&mut state, package, uid)?;
        // Build the same validated receipt as an ordinary import. Only publish
        // its exact materialized candidate after the synchronous WAL append succeeds.
        let snapshot = super::partition_wal::EncodedSnapshot::new(repaired.snapshot)?;
        let candidate = snapshot.player()?;
        self.reserve_template_room()?;
        self.store
            .as_mut()
            .expect("persistent store")
            .append_prepared_template(uid, snapshot)?;
        self.publish_prepared_template(uid, candidate);
        Ok(true)
    }

    /// Explicit operator operation; do not run during regular sync, restart or template creation.
    pub(super) fn control_claim_earned_record_restoration(
        &mut self, uid: &str, now: i64,
    ) -> anyhow::Result<usize> {
        ensure!(uid == "1" && self.store.is_some() && self.known_player(uid)?,
            "Record Restoration catch-up requires an existing persistent local player");
        self.commit_required_request(
            uid, now, crate::persist::OP_RETRO_TRAIL_REWARD,
            dtnext_store::wal::AppendDurability::Sync,
            "Record Restoration catch-up requires persistent storage",
            |staged, package| {
                let package = package.ok_or_else(|| crate::ShardError::unavailable("Content package unavailable"))?;
                Ok(dtnext_rules::claim_earned_retro_trails(&mut staged.player, package, now)?)
            },
        ).map_err(|err| anyhow::anyhow!("Record Restoration catch-up failed ({}): {}",
            err.status, String::from_utf8_lossy(&err.body)))
    }

    pub(super) fn control_import_save(
        &mut self,
        uid: &str,
        bytes: &[u8],
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError> {
        use SaveImportError::{Conflict, Invalid};

        if !valid_save_uid(uid) {
            return Err(Invalid(INVALID_SAVE_UID));
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let mut input: Value =
            dtnext_json::from_slice(bytes).map_err(|_| Invalid("存档 JSON 无效"))?;
        if input.get("user").is_some() {
            if input
                .get("result")
                .is_some_and(|result| result.as_i64() != Some(0))
            {
                return Err(Invalid("syncData 响应未成功"));
            }
            input = input["user"].take();
        }
        let save = input
            .as_object_mut()
            .ok_or(Invalid("存档必须包含玩家对象"))?;
        for (partition, key) in [("troop", "chars"), ("dungeon", "stages")] {
            if !save
                .get(partition)
                .and_then(|value| value.get(key))
                .is_some_and(Value::is_object)
            {
                return Err(Invalid("存档必须包含 troop.chars 和 dungeon.stages 对象"));
            }
        }
        if !save.get("inventory").is_some_and(Value::is_object) {
            return Err(Invalid("存档缺少 inventory 对象"));
        }
        let status = save
            .get_mut("status")
            .and_then(Value::as_object_mut)
            .ok_or(Invalid("存档缺少 status 对象"))?;
        let source_uid = status.get("uid").and_then(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .or_else(|| value.as_u64().map(|uid| uid.to_string()))
        });
        let nickname = status
            .get("nickName")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let level = status.get("level").and_then(Value::as_i64);

        let store = self
            .store
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("player import requires persistent storage"))?;
        let resident = self.players.contains_key(uid);
        let existed = resident || store.has_player(uid)?;
        let result = SaveImport {
            source_uid,
            nickname,
            level,
            existed,
        };
        match (mode, existed) {
            (SaveImportMode::Preview, _) => return Ok(result),
            (SaveImportMode::Create, true) => {
                return Err(Conflict("目标已有存档，请重新预览后确认覆盖"))
            }
            (SaveImportMode::Replace, false) => {
                return Err(Conflict("目标存档不存在，请重新预览后创建"))
            }
            _ => {}
        }

        if existed {
            self.player_mut(uid)?;
        }
        let _replacement = self.resources.begin_save_replace(uid).map_err(Conflict)?;
        status.insert("uid".into(), Value::String(uid.to_owned()));
        save.remove(dtnext_state::EXT_PARTITION);
        let mut state = PlayerState::from_save_shared(
            serde_json::to_vec(&input)
                .map_err(anyhow::Error::from)?
                .into(),
        )?;
        let repair =
            dtnext_rules::save_repair::prepare(&mut state, self.resources.package.as_deref(), uid)?;
        repair.apply(&mut state)?;
        state.clear_dirty();
        if let Some(player) = self.players.get(uid) {
            state.prepare_replacement_delta(&player.player)?;
        }

        self.store.as_mut().expect("persistent store").append_save_import(uid, state.storage_bytes(), existed)?;
        self.social_directory.observe_name(self.shard_id, uid, dtnext_rules::social_profile::nickname(&mut state));
        if let Some(player) = self.players.get_mut(uid) {
            player.publish_state(state);
            player.clear_derived_caches();
        }
        tracing::info!(uid, replaced = existed, "imported player save");
        Ok(result)
    }
}
