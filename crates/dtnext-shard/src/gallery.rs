//! 形艺特辑：候选态校验与编码完成后写版本化分区收据，再发布状态。
use super::*;
use serde_json::{json, Map, Value};

impl ShardWorker {
    pub(super) fn gallery_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
        thumbnail: Option<String>,
        origin: &str,
    ) -> ShardResult {
        let state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(state, self.package.clone());
        let mut result = if action == "getThumbnailUrl" {
            let ids = args
                .get("idList")
                .and_then(Value::as_array)
                .filter(|ids| ids.len() <= 100 && ids.iter().all(Value::is_string))
                .ok_or_else(|| ShardError::from(RuleError::bad_request("无效的杂志页列表")))?;
            let mut urls = Vec::with_capacity(ids.len());
            for id in ids {
                let id = id.as_str().expect("validated id");
                let leaf = staged.player.get(&["gallery", "leafMap", id]);
                let image = staged.player.get(&["dnExt", "galleryThumbnails", id]);
                let version = leaf
                    .as_ref()
                    .and_then(|leaf| leaf.get("version"))
                    .and_then(Value::as_i64);
                let image_version = image
                    .as_ref()
                    .and_then(|image| image.get("version"))
                    .and_then(Value::as_i64);
                let present = image
                    .as_ref()
                    .and_then(|image| image.get("data"))
                    .and_then(Value::as_str)
                    .is_some_and(|data| !data.is_empty());
                urls.push(
                    if version.is_some() && version == image_version && present {
                        format!(
                            "{origin}/gallery/thumbnail?uid={}&leafId={}&version={}",
                            escape(uid),
                            escape(id),
                            version.unwrap()
                        )
                    } else {
                        String::new()
                    },
                );
            }
            json!({"url":urls})
        } else {
            dtnext_rules::gallery::execute(
                &mut staged.player,
                self.package.as_deref(),
                now,
                action,
                args,
            )
            .map_err(ShardError::from)?
        };
        if action == "saveDiyMagazineV1" || action == "saveDiyMagazineV2" {
            let id = args
                .get("magazine")
                .and_then(|v| v.get("leafId"))
                .and_then(Value::as_str)
                .ok_or_else(|| ShardError::from(RuleError::bad_request("缺少杂志页 ID")))?;
            let leaf = staged
                .player
                .get(&["gallery", "leafMap", id])
                .unwrap_or(Value::Null);
            let version = leaf.get("version").and_then(Value::as_i64).unwrap_or(0);
            let empty = leaf.get("charSkin").is_none_or(Value::is_null)
                && leaf
                    .get("decorList")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty);
            // 整体替换隐藏对象，删除时也保留正确的脏位；旧缩略图绝不配上新编辑正文。
            let mut images = staged
                .player
                .get(&["dnExt", "galleryThumbnails"])
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            if let Some(data) = thumbnail.filter(|_| !empty) {
                images.insert(id.to_string(), json!({"version":version,"data":data}));
            } else {
                images.remove(id);
            }
            staged
                .player
                .set_value(&["dnExt", "galleryThumbnails"], Value::Object(images))
                .map_err(anyhow_to_shard)?;
        }
        let mut partitions = Map::new();
        let keys = staged
            .player
            .persist_dirty_partitions()
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let current = self.players.get_mut(uid).expect("gallery player prepared");
        for key in keys {
            let value = staged.player.get(&[&key]);
            if value != current.player.get(&[&key]) {
                if let Some(value) = value {
                    partitions.insert(key, value);
                }
            }
        }
        let delta = staged.take_delta_part();
        let delta: Value =
            serde_json::from_slice(&[b"{".as_slice(), delta.as_bytes(), b"}".as_slice()].concat())
                .map_err(|error| ShardError::internal(error.to_string()))?;
        result
            .as_object_mut()
            .ok_or_else(|| ShardError::internal("invalid gallery result"))?
            .insert("playerDataDelta".to_string(), delta);
        let bytes =
            serde_json::to_vec(&result).map_err(|error| ShardError::internal(error.to_string()))?;
        if !partitions.is_empty() {
            let payload = serde_json::to_vec(&json!({"galleryVersion":1,"partitions":partitions}))
                .map_err(|error| ShardError::internal(error.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("形艺特辑写入需要持久化日志"))?
                .append_checked(now, uid, persist::OP_GALLERY_COMMIT, &payload)
                .map_err(anyhow_to_shard)?;
        }
        let current = self.players.get_mut(uid).expect("gallery player prepared");
        current.player = staged.player;
        current.cache = None;
        current.building_cache = None;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    pub(super) fn gallery_thumbnail(
        &mut self,
        uid: &str,
        leaf_id: &str,
        version: i64,
    ) -> ShardResult {
        // 公开图片读取不物化任意 UID、不创建玩家或触发周期刷新。
        let known = self.players.contains_key(uid)
            || match self.store.as_ref() {
                Some(store) => {
                    store.pending.contains_key(uid)
                        || store
                            .db
                            .load_player(uid)
                            .map_err(anyhow_to_shard)?
                            .is_some()
                }
                None => false,
            };
        if !known {
            return Ok(ShardReply {
                bytes: Bytes::new(),
                gzip: false,
            });
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let leaf = player.player.get(&["gallery", "leafMap", leaf_id]);
        let image = player.player.get(&["dnExt", "galleryThumbnails", leaf_id]);
        let image = image.filter(|image| {
            image.get("version").and_then(Value::as_i64) == Some(version)
                && leaf
                    .as_ref()
                    .and_then(|leaf| leaf.get("version"))
                    .and_then(Value::as_i64)
                    == Some(version)
        });
        let data = image
            .as_ref()
            .and_then(|image| image.get("data"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(ShardReply {
            bytes: Bytes::copy_from_slice(data.as_bytes()),
            gzip: false,
        })
    }
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(super) fn replay(state: &mut PlayerState, payload: &Value) -> Result<()> {
    anyhow::ensure!(
        payload.get("galleryVersion").and_then(Value::as_i64) == Some(1),
        "unknown gallery receipt version"
    );
    let parts = payload
        .get("partitions")
        .and_then(Value::as_object)
        .context("missing gallery partitions")?;
    let mut staged = state.fork();
    for (key, value) in parts {
        anyhow::ensure!(
            matches!(
                key.as_str(),
                "gallery"
                    | "dnExt"
                    | "inventory"
                    | "consumable"
                    | "status"
                    | "building"
                    | "skin"
                    | "avatar"
                    | "background"
                    | "homeTheme"
                    | "troop"
            ) && value.is_object(),
            "invalid gallery receipt partition"
        );
        staged.set_value(&[key], value.clone())?;
    }
    *state = staged;
    Ok(())
}
