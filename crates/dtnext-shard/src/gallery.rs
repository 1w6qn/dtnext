//! 形艺特辑：候选态校验与编码完成后写版本化分区收据，再发布状态。
use super::*;
use crate::player_ops::gallery::GalleryUpdate;
use dtnext_rules::gallery;
use serde_json::{json, Value};

impl ShardWorker {
    pub(super) fn gallery_update(
        &mut self,
        uid: &str,
        now: i64,
        update: GalleryUpdate,
    ) -> ShardResult {
        self.gallery_response(uid, now, |state, package| {
            let package = package
                .ok_or_else(|| RuleError::internal("内容包未加载，无法处理形艺特辑"))?;
            gallery::initialize(state)?;
            let result = match update {
                GalleryUpdate::FirstRewards => gallery::first_rewards(state, package, now)?,
                GalleryUpdate::ChangeSquad { squad } => {
                    gallery::change_squad(state, package, now, squad.as_deref())?
                }
                GalleryUpdate::CollectionRewards { set_id, mission_id } => {
                    gallery::collection_rewards(
                        state, package, now, set_id.as_deref(), mission_id.as_deref(),
                    )?
                }
                GalleryUpdate::SaveMagazine { magazine, thumbnail } => {
                    let id = gallery::save_magazine(state, package, now, &magazine)?;
                    save_thumbnail(state, id, thumbnail)?;
                    json!({})
                }
            };
            Ok(result)
        })
    }

    pub(super) fn gallery_thumbnail_urls(
        &mut self,
        uid: &str,
        now: i64,
        id_list: Option<Vec<String>>,
        origin: &str,
    ) -> ShardResult {
        self.gallery_response(uid, now, |state, _| {
            let ids = id_list
                .filter(|ids| ids.len() <= 100)
                .ok_or_else(|| RuleError::bad_request("无效的杂志页列表"))?;
            let mut urls = Vec::with_capacity(ids.len());
            for id in &ids {
                let leaf = state.get(&["gallery", "leafMap", id]);
                let image = state.get(&["dnExt", "galleryThumbnails", id]);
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
            Ok(json!({"url":urls}))
        })
    }

    fn gallery_response(
        &mut self,
        uid: &str,
        now: i64,
        apply: impl FnOnce(&mut PlayerState, Option<&Package>) -> Result<Value, ShardError>,
    ) -> ShardResult {
        let state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(state, self.resources.package.clone());
        let mut result = apply(&mut staged.player, self.resources.package.as_deref())?;
        let current = self.players.get_mut(uid).expect("gallery player prepared");
        let partitions = persist::changed_partitions(&mut current.player, &mut staged.player);
        let delta = staged.take_delta_part();
        let delta: Value =
            dtnext_json::from_slice(&[b"{".as_slice(), delta.as_bytes(), b"}".as_slice()].concat())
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
        current.publish_state(staged.player);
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
                Some(store) => store.has_player(uid).map_err(anyhow_to_shard)?,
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

fn save_thumbnail(
    state: &mut PlayerState,
    id: &str,
    thumbnail: Option<String>,
) -> Result<(), ShardError> {
    let leaf = state
        .get(&["gallery", "leafMap", id])
        .unwrap_or(Value::Null);
    let version = leaf.get("version").and_then(Value::as_i64).unwrap_or(0);
    let empty = leaf.get("charSkin").is_none_or(Value::is_null)
        && leaf
            .get("decorList")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
    // 整体替换隐藏对象，删除时也保留正确的脏位；旧缩略图绝不配上新编辑正文。
    let mut images = state
        .get(&["dnExt", "galleryThumbnails"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if let Some(data) = thumbnail.filter(|_| !empty) {
        images.insert(id.to_string(), json!({"version":version,"data":data}));
    } else {
        images.remove(id);
    }
    state
        .set_value(&["dnExt", "galleryThumbnails"], Value::Object(images))
        .map_err(anyhow_to_shard)?;
    Ok(())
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
