use crate::*;
use crate::player_ops::gallery::GalleryUpdate;
use dtnext_rules::gallery;
use serde_json::{json, Value};

impl ShardWorker {
    pub(crate) fn gallery_update(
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

    pub(crate) fn gallery_thumbnail_urls(
        &mut self,
        uid: &str,
        now: i64,
        ids: Vec<String>,
        origin: &str,
    ) -> ShardResult {
        self.gallery_response(uid, now, |state, _| {
            let mut urls = Vec::with_capacity(ids.len());
            for id in &ids {
                urls.push(
                    if let Some((version, _)) = current_thumbnail(state, id) {
                        format!(
                            "{origin}/gallery/thumbnail?uid={}&leafId={}&version={version}",
                            escape(uid),
                            escape(id),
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
        self.request(uid, now, persist::OP_GALLERY_COMMIT)
            .require_store("形艺特辑写入需要持久化日志")
            .commit_object("invalid gallery result", &[], apply)
    }

    pub(crate) fn gallery_thumbnail(
        &mut self,
        uid: &str,
        leaf_id: &str,
        version: i64,
    ) -> ShardResult {
        // 公开图片读取不物化任意 UID、不创建玩家或触发周期刷新。
        let Some(player) = self.find_player_mut(uid)? else {
            return Ok(ShardReply::plain(Bytes::new()));
        };
        let data = current_thumbnail(&mut player.player, leaf_id)
            .filter(|(current, _)| *current == version)
            .map(|(_, data)| data.into_owned())
            .unwrap_or_default();
        Ok(ShardReply::plain(data))
    }
}

fn current_thumbnail<'a>(state: &'a mut PlayerState, id: &str) -> Option<(i64, std::borrow::Cow<'a, str>)> {
    let version = state.get_i64(&["gallery", "leafMap", id, "version"])?;
    let image = state.object_row(&["dnExt", "galleryThumbnails", id])?;
    if image.get_i64("version")? != version {
        return None;
    }
    let data = image.get_str("data")?;
    (!data.is_empty()).then_some((version, data))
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
    let mut images = match state.get(&["dnExt", "galleryThumbnails"]) {
        Some(Value::Object(images)) => images,
        _ => serde_json::Map::new(),
    };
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
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").expect("write to string");
        }
    }
    out
}
