//! /performanceStory/startStory —— 演出剧情开始（解锁标记）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/user/progress.ts：
//! - 演出剧情 id 集合 = DisplayMetaTable.storyVariantData 中 template 以
//!   PerformanceStory 开头的变体键及其 storyId（客户端可能上送两者）；
//! - 未登记 id fail-closed（HTTP 400），成功时写 performanceStory.unlock[storyId] = 1。
//!
//! performanceStory 分区整体读改写：unlock 是嵌套对象，状态层对非整数 JSON 落 Raw
//! 叶子，按子路径写会报 hits a non-object。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub const DISPLAY_META_TABLE: &str = "display_meta_table";
pub const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";
pub const STORY_VARIANT_FIELD: &str = "StoryVariantData";
pub const PERFORMANCE_TEMPLATE_PREFIX: &str = "PerformanceStory";

/// 演出剧情 id 集合（变体键 + storyId）；数据缺失时为空集（调用方 fail-closed）。
pub fn performance_story_ids(package: Option<&Package>) -> Vec<String> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS) else {
        return Vec::new();
    };
    let Some(list) = root.list(STORY_VARIANT_FIELD) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(template) = value.str("Template") else {
            continue;
        };
        if !template.starts_with(PERFORMANCE_TEMPLATE_PREFIX) {
            continue;
        }
        out.push(key.to_string());
        if let Some(story_id) = value.str("StoryId") {
            if !story_id.is_empty() {
                out.push(story_id.to_string());
            }
        }
    }
    out
}

/// 开始演出剧情：校验登记后写 performanceStory.unlock[storyId] = 1。
pub fn start_story(
    state: &mut PlayerState,
    package: Option<&Package>,
    story_id: &str,
) -> Result<bool, RuleError> {
    let id = story_id.trim();
    if id.is_empty() {
        return Err(RuleError::bad_request("未知演出剧情：(空)"));
    }
    if !performance_story_ids(package).iter().any(|known| known == id) {
        return Err(RuleError::bad_request(format!("未知演出剧情：{id}")));
    }
    let mut root = match state.get(&["performanceStory"]) {
        Some(value) if value.is_object() => value,
        _ => json!({}),
    };
    let map = root.as_object_mut().expect("performanceStory root is an object");
    let unlock = map
        .entry("unlock")
        .or_insert_with(|| Value::Object(Default::default()));
    if !unlock.is_object() {
        *unlock = Value::Object(Default::default());
    }
    let unlock = unlock.as_object_mut().expect("performanceStory.unlock is an object");
    if unlock.get(id) == Some(&json!(1)) {
        return Ok(false);
    }
    unlock.insert(id.to_string(), json!(1));
    state.set_value(&["performanceStory"], root)?;
    Ok(true)
}
