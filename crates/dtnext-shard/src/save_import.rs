//! 官服全量存档导入。预览不物化玩家，提交后全量同步读取新状态。

use serde_json::Value;

use crate::{PlayerState, ShardWorker};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveImportMode {
    Preview,
    Create,
    Replace,
}

pub struct SaveImport {
    pub source_uid: Option<String>,
    pub nickname: Option<String>,
    pub level: Option<i64>,
    pub existed: bool,
}

pub enum SaveImportError {
    Invalid(&'static str),
    Conflict(&'static str),
    Storage(anyhow::Error),
}

impl From<anyhow::Error> for SaveImportError {
    fn from(err: anyhow::Error) -> Self {
        Self::Storage(err)
    }
}

impl ShardWorker {
    pub(super) fn control_import_save(
        &mut self,
        uid: &str,
        bytes: &[u8],
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError> {
        use SaveImportError::{Conflict, Invalid};

        if uid.is_empty() || uid.chars().count() > 64 || uid.chars().any(char::is_control) {
            return Err(Invalid("目标 UID 必须为 1 至 64 个非控制字符"));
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

        store.append_save_import(uid, state.storage_bytes(), resident)?;
        self.social_directory.observe_name(self.shard_id, uid, dtnext_rules::social_profile::nickname(&mut state));
        if let Some(player) = self.players.get_mut(uid) {
            player.publish_state(state);
        }
        tracing::info!(uid, replaced = existed, "imported player save");
        Ok(result)
    }
}
